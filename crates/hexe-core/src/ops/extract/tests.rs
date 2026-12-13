//! Tests for the extractor operations.
//!
//! Three kinds of evidence, per operation:
//!
//! - **CyberChef's own pairs** (`testdata/cyberchef/extract.toml`), quoted
//!   as data, with every deliberate difference stated there.
//! - **Edge cases against CyberChef's patterns** (`edge_cases.json`): HEXE's
//!   own inputs (adjacent results, results at both ends of the input,
//!   overlapping candidates, labels of 63 and 64 characters, ...) with the
//!   answer CyberChef's pattern gives in a backtracking engine that has
//!   look-around. This pins the rewrite of each pattern for the `regex`
//!   crate.
//! - **Known answers from a standard** (the RFC or FIPS text named at each
//!   test), refusals, caps, costs, and a no-panic property per operation.

use std::sync::atomic::AtomicBool;

use proptest::prelude::*;
use regex::bytes::RegexBuilder;
use serde_json::{json, Value};

use super::{domains, hashes, patterns, CATALOG};
use crate::ops::{lookup, ArgKind, ArgsError, OpCx, OpError, OpSpec, Operation};

fn build(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn run(id: &str, args: Value, input: &[u8]) -> Vec<u8> {
    build(id, args).apply(input).expect("applies")
}

fn text(id: &str, args: Value, input: &str) -> String {
    String::from_utf8(run(id, args, input.as_bytes())).expect("text out")
}

fn refusal(id: &str, args: Value) -> ArgsError {
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

/// The lowest cap `op` still runs under on `input`, checked from both sides.
fn assert_cap(op: &dyn Operation, input: &[u8]) {
    let out = op.apply(input).expect("applies");
    assert!(!out.is_empty(), "the sample must produce output");
    assert_eq!(op.apply_within(input, out.len()).as_ref(), Ok(&out));
    assert_eq!(
        op.apply_within(input, out.len() - 1),
        Err(OpError::OutputTooLarge {
            limit: out.len() - 1
        })
    );
}

// ---- CyberChef's own pairs ---------------------------------------------------

#[test]
fn cyberchef_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/extract.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 34);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let steps = case["steps"].as_array().expect("steps");
        let built: Result<Vec<Box<dyn Operation>>, ArgsError> = steps
            .iter()
            .map(|step| {
                let mut args = serde_json::to_value(step).expect("JSON");
                let map = args.as_object_mut().expect("a table");
                let op = map.remove("op").expect("op");
                (lookup(op.as_str().expect("id")).expect("registered").build)(&args)
            })
            .collect();
        if let Some(refused) = case.get("build_error") {
            // A deliberate difference: hexe refuses what CyberChef accepts.
            assert!(case.get("why").is_some(), "{name}: say why");
            assert_eq!(
                built.expect_err(name).to_string(),
                refused.as_str().expect("text"),
                "{name}"
            );
            continue;
        }
        let mut data = case["input"].as_str().expect("input").as_bytes().to_vec();
        for op in built.expect(name) {
            data = op.apply(&data).expect(name);
        }
        let want = match case.get("hexe") {
            // A deliberate difference: hexe's answer, and why.
            Some(hexe) => {
                assert!(case.get("why").is_some(), "{name}: say why");
                assert_ne!(hexe, &case["expected"], "{name}: not a difference");
                hexe
            }
            None => &case["expected"],
        };
        assert_eq!(
            String::from_utf8_lossy(&data),
            want.as_str().expect("expected"),
            "{name}"
        );
    }
}

// ---- edge cases against CyberChef's patterns ---------------------------------

#[test]
fn edge_cases_match_cyberchefs_patterns_in_a_backtracking_engine() {
    let data: Value = serde_json::from_str(include_str!("edge_cases.json")).expect("valid JSON");
    let cases = data["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 213);
    let mut per_op = std::collections::BTreeMap::<&str, usize>::new();
    for case in cases {
        let op = case["op"].as_str().expect("op");
        let input = case["input"].as_str().expect("input");
        let got = run(op, case["args"].clone(), input.as_bytes());
        assert_eq!(
            String::from_utf8_lossy(&got),
            case["expected"].as_str().expect("expected"),
            "{op} {} on {input:?}",
            case["args"]
        );
        *per_op.entry(op).or_default() += 1;
    }
    // Every operation whose pattern was rewritten is in the file.
    for id in [
        "regex",
        "strings",
        "extract-ips",
        "extract-emails",
        "extract-urls",
        "extract-domains",
        "extract-hashes",
    ] {
        assert!(per_op.get(id).is_some_and(|n| *n >= 20), "{id}");
    }
}

// ---- regex ---------------------------------------------------------------------

/// RFC 3986 appendix B: the expression that splits a URI reference, and the
/// groups it gives for the RFC's own example. Groups 6 and 7 take no part.
#[test]
fn regex_lists_the_groups_of_rfc3986_appendix_b() {
    let pattern = r"^(([^:/?#]+):)?(//([^/?#]*))?([^?#]*)(\?([^#]*))?(#(.*))?";
    let uri = "http://www.ics.uci.edu/pub/ietf/uri/#Related";
    assert_eq!(
        text(
            "regex",
            json!({"pattern": pattern, "output": "list_groups"}),
            uri
        ),
        // CyberChef prints `undefined` for groups 6 and 7; hexe prints
        // nothing for a group that took no part.
        "http:\nhttp\n//www.ics.uci.edu\nwww.ics.uci.edu\n/pub/ietf/uri/\n\n\n#Related\nRelated"
    );
    assert_eq!(
        text(
            "regex",
            json!({"pattern": pattern, "output": "list_matches_groups"}),
            uri
        ),
        "http://www.ics.uci.edu/pub/ietf/uri/#Related\n  Group 1: http:\n  Group 2: http\n  \
         Group 3: //www.ics.uci.edu\n  Group 4: www.ics.uci.edu\n  Group 5: /pub/ietf/uri/\n  \
         Group 6: \n  Group 7: \n  Group 8: #Related\n  Group 9: Related"
    );
    assert_eq!(text("regex", json!({"pattern": pattern}), uri), uri);
}

#[test]
fn regex_list_formats_and_the_total_line_are_cyberchefs() {
    let args = |output: &str, total: bool| json!({"pattern": "(a)(b)?", "output": output, "display_total": total});
    assert_eq!(text("regex", args("list_matches", false), "ab a"), "ab\na");
    // The last group of the last match is empty: its line break is the one
    // CyberChef cuts off.
    assert_eq!(
        text("regex", args("list_groups", false), "ab a"),
        "a\nb\na\n"
    );
    assert_eq!(
        text("regex", args("list_matches_groups", false), "ab a"),
        "ab\n  Group 1: a\n  Group 2: b\na\n  Group 1: a\n  Group 2: "
    );
    assert_eq!(
        text("regex", args("list_matches", true), "ab a"),
        "Total found: 2\n\nab\na"
    );
    // No match: nothing, or the total line less its last line break.
    assert_eq!(text("regex", args("list_matches", false), "xyz"), "");
    assert_eq!(
        text("regex", args("list_matches", true), "xyz"),
        "Total found: 0\n"
    );
    // The list is the default (CyberChef's default is Highlight matches,
    // which is HTML there and the unchanged input here).
    assert_eq!(text("regex", json!({"pattern": "b"}), "abc"), "b");
}

#[test]
fn regex_highlight_returns_the_input_with_the_total_when_asked() {
    let args =
        |total: bool| json!({"pattern": "a(b)", "output": "highlight", "display_total": total});
    assert_eq!(text("regex", args(false), "ab <ab>"), "ab <ab>");
    assert_eq!(
        text("regex", args(true), "ab <ab>"),
        "Total found: 2\n\nab <ab>"
    );
    assert_eq!(
        run("regex", args(true), b"\xFF\x00"),
        b"Total found: 0\n\n\xFF\x00"
    );
}

#[test]
fn regex_walks_empty_matches_as_javascript_does() {
    // JavaScript: "", "aaa", and "" again at the end.
    let args = |pattern: &str, unicode: bool| json!({"pattern": pattern, "unicode": unicode, "display_total": true});
    assert_eq!(
        text("regex", args("a*", true), "baaa"),
        "Total found: 3\n\n\naaa\n"
    );
    // After an empty match the search moves on one character (Unicode on)
    // or one byte (off).
    assert_eq!(
        text("regex", args("x*", true), "éa"),
        "Total found: 3\n\n\n\n"
    );
    assert_eq!(
        text("regex", args("x*", false), "éa"),
        "Total found: 4\n\n\n\n\n"
    );
    assert_eq!(text("regex", args("x*", true), ""), "Total found: 1\n\n");
}

#[test]
fn regex_passes_through_an_empty_pattern_caret_and_dollar_like_cyberchef() {
    for pattern in ["", "^", "$"] {
        let op = build(
            "regex",
            json!({"pattern": pattern, "display_total": true, "output": "list_groups"}),
        );
        assert_eq!(op.apply(b"a\nb\xFF").unwrap(), b"a\nb\xFF", "{pattern:?}");
        assert_eq!(op.warning(), Some("Pattern is empty"));
        assert_eq!(
            op.apply_within(b"abc", 2),
            Err(OpError::OutputTooLarge { limit: 2 })
        );
    }
    assert_eq!(build("regex", json!({"pattern": "a"})).warning(), None);
}

#[test]
fn regex_flags() {
    let list = |args: Value, input: &str| text("regex", args, input);
    // Case insensitive is on by default, as in CyberChef.
    assert_eq!(list(json!({"pattern": "a+"}), "aAa b"), "aAa");
    assert_eq!(
        list(json!({"pattern": "a+", "case_insensitive": false}), "aAa b"),
        "a\na"
    );
    // So is "^ and $ match at newlines".
    assert_eq!(list(json!({"pattern": "^b$"}), "a\nb\nc"), "b");
    assert_eq!(
        list(json!({"pattern": "^b$", "multiline": false}), "a\nb\nc"),
        ""
    );
    assert_eq!(list(json!({"pattern": "a.b"}), "a\nb"), "");
    assert_eq!(
        list(json!({"pattern": "a.b", "dot_all": true}), "a\nb"),
        "a\nb"
    );
    // Unicode on: classes follow Unicode. Off: ASCII, as in JavaScript;
    // off is the default, as in CyberChef (TX-T1R should-fix 12).
    assert_eq!(
        list(json!({"pattern": r"\w+", "unicode": true}), "héllo"),
        "héllo"
    );
    assert_eq!(
        list(json!({"pattern": r"\w+", "unicode": false}), "héllo"),
        "h\nllo"
    );
    assert_eq!(list(json!({"pattern": r"\w+"}), "héllo"), "h\nllo");
    assert_eq!(
        list(json!({"pattern": "(?<year>\\d{4})"}), "in 2026"),
        "2026"
    );
}

#[test]
fn regex_searches_bytes_that_are_not_utf8() {
    // Unicode off: any byte can be matched.
    assert_eq!(
        run(
            "regex",
            json!({"pattern": r"[\x80-\xFF]+", "unicode": false}),
            b"a\xFF\xFEb\x80"
        ),
        b"\xFF\xFE\n\x80"
    );
    // Unicode on: a byte that is not UTF-8 is in no class and is no `.`.
    assert_eq!(
        run(
            "regex",
            json!({"pattern": r".+", "unicode": true}),
            b"ab\xFFcd"
        ),
        b"ab\ncd"
    );
    assert_eq!(
        run("regex", json!({"pattern": r"(?-u:\xFF)."}), b"ab\xFFcd"),
        b"\xFFc"
    );
}

#[test]
fn regex_refuses_a_bad_pattern_with_its_position() {
    for (pattern, want) in [
        ("abc(def", "pattern: regex: unclosed group at 3"),
        (
            "a(?=b)",
            "pattern: regex: look-around, including look-ahead and look-behind, is not supported at 1",
        ),
        (
            r"(a)\1",
            "pattern: regex: backreferences are not supported at 3",
        ),
        ("a{2,1}", "pattern: regex: invalid repetition count range, the start must be <= the end at 1"),
        (
            r"\w{1000}{1000}",
            "pattern: regex: the pattern is too large once compiled",
        ),
    ] {
        let e = refusal("regex", json!({"pattern": pattern}));
        assert_eq!(e.to_string(), want, "{pattern}");
        assert_eq!(e.key(), Some("pattern"));
    }
    // The pattern cap: at it builds, over it is refused.
    let at = "a".repeat(crate::ops::MAX_PATTERN);
    assert!((lookup("regex").unwrap().build)(&json!({"pattern": at})).is_ok());
    let over = "a".repeat(crate::ops::MAX_PATTERN + 1);
    assert_eq!(
        refusal("regex", json!({"pattern": over})).to_string(),
        "pattern: over 4 KiB"
    );
    assert_eq!(
        refusal("regex", json!({"output": "html"})).key(),
        Some("output")
    );
}

#[test]
fn regex_presets_find_their_examples() {
    let sample =
        "ip 192.168.0.1/24 v6 2001:db8::ff00:42:8329 ::ffff:192.0.2.1 mail Jo.Doe@Example.COM \
                  url https://www.example.com:8080/a/b.html?x=1, dom www.xn--bcher-kva.example \
                  C:\\Users\\jo\\file.txt /usr/local/bin/hexe 00:1A:2b:3c:4d:5e \
                  123e4567-e89b-12d3-a456-426614174000 2026-11-30 30/11/2026 11/30/2026";
    for (preset, want) in [
        ("ipv4", "192.168.0.1/24\n192.0.2.1"),
        ("ipv6", "2001:db8::ff00:42:8329\n::ffff:192.0.2.1"),
        ("email", "Jo.Doe@Example.COM"),
        ("url", "https://www.example.com:8080/a/b.html?x=1"),
        (
            "domain",
            "Jo.Doe\nExample.COM\nwww.example.com\nb.html\nwww.xn--bcher-kva.example\nfile.txt",
        ),
        ("windows_path", "C:\\Users\\jo\\file.txt"),
        (
            "unix_path",
            "/24\n/www.example.com\n/a/b.html\n/usr/local/bin/hexe\n/11/2026\n/30/2026",
        ),
        ("mac", "00:1A:2b:3c:4d:5e"),
        ("uuid", "123e4567-e89b-12d3-a456-426614174000"),
        ("date_ymd", "2026-11-30\n2026 11/30"),
        ("date_dmy", "30/11/2026"),
        ("date_mdy", "11/30/2026"),
    ] {
        // A preset is used instead of the Pattern field, whatever the
        // Unicode switch says.
        let args = json!({"preset": preset, "pattern": "(", "unicode": false});
        assert_eq!(text("regex", args, sample), want, "{preset}");
    }
    assert_eq!(
        text(
            "regex",
            json!({"preset": "strings"}),
            "ab\x01abcd\x02a b!c\x03"
        ),
        "abcd\na b!c"
    );
    // The presets keep CyberChef's capture groups.
    assert_eq!(
        text(
            "regex",
            json!({"preset": "url", "output": "list_groups"}),
            "see ftp://ftp.example.org:21/pub."
        ),
        "ftp://\nftp.example.org\n:21\n/pub"
    );
    // The switches still apply: the Domain preset is lower-case only when
    // case insensitivity is off, as CyberChef's is.
    assert_eq!(
        text(
            "regex",
            json!({"preset": "domain", "case_insensitive": false}),
            "Example.COM example.com"
        ),
        "example.com"
    );
    // HEXE's IPv6 preset reads a dotted tail and the longest form.
    assert_eq!(
        text(
            "regex",
            json!({"preset": "ipv6"}),
            "1:2:3:4:5:6:7:8 ::1 1:2:3:4:5:6:192.0.2.33 fe80::"
        ),
        "1:2:3:4:5:6:7:8\n::1\n1:2:3:4:5:6:192.0.2.33\nfe80::"
    );
}

#[test]
fn regex_output_cap_and_cost() {
    for output in [
        "list_matches",
        "list_groups",
        "list_matches_groups",
        "highlight",
    ] {
        for total in [false, true] {
            let op = build(
                "regex",
                json!({"pattern": "(a)(b)?", "output": output, "display_total": total}),
            );
            assert_cap(op.as_ref(), b"ab a ab a");
        }
    }
    // Cost: linear in the input, scaled by the size of the pattern.
    let small = build("regex", json!({"pattern": "a"}));
    let large = build("regex", json!({"pattern": "a".repeat(1024)}));
    assert_eq!(small.cost(0).work, 1);
    assert_eq!(small.cost(64 * 1024).work, 1025);
    assert_eq!(large.cost(64 * 1024).work, 1025 * 5);
    assert_eq!(small.cost(1 << 20).memory, 0);
}

// ---- strings -------------------------------------------------------------------

/// POSIX.1-2017, `strings`: sequences of at least `-n` printable characters
/// (default 4). The bytes are the start of an ELF file's string data; the
/// answer is what `strings` prints for them.
#[test]
fn strings_prints_what_the_posix_tool_prints() {
    let binary: &[u8] =
        b"\x7fELF\x02\x01\x01\x00/lib64/ld-linux-x86-64.so.2\x00\x04\x00GNU\x00libc.so.6\x00\x01abc\x00puts\x00";
    assert_eq!(
        run("strings", json!({}), binary),
        b"/lib64/ld-linux-x86-64.so.2\nlibc.so.6\nputs"
    );
    assert_eq!(
        run("strings", json!({"min_length": 3}), binary),
        b"ELF\n/lib64/ld-linux-x86-64.so.2\nGNU\nlibc.so.6\nabc\nputs"
    );
    // At both ends of the input, and next to each other.
    assert_eq!(run("strings", json!({}), b"abcd\x01efgh"), b"abcd\nefgh");
    assert_eq!(run("strings", json!({}), b"abc"), b"");
}

#[test]
fn strings_encodings_look_for_a_nul_beside_each_character() {
    let le = b"\x01h\x00e\x00l\x00l\x00o\x00\x02abcd";
    let be = b"\x01\x00h\x00e\x00l\x00l\x00o\x02abcd";
    assert_eq!(
        run("strings", json!({"encoding": "le16"}), le),
        b"h\x00e\x00l\x00l\x00o\x00"
    );
    assert_eq!(
        run("strings", json!({"encoding": "be16"}), be),
        b"\x00h\x00e\x00l\x00l\x00o"
    );
    // The same bytes read the other way round are a shorter string.
    assert_eq!(
        run("strings", json!({"encoding": "le16"}), be),
        b"h\x00e\x00l\x00l\x00"
    );
    // All: with or without the NUL bytes, which stay in the result.
    assert_eq!(
        run("strings", json!({"encoding": "all"}), le),
        b"h\x00e\x00l\x00l\x00o\x00\nabcd"
    );
    // Three characters with NUL bytes are not four characters.
    assert_eq!(
        run("strings", json!({"encoding": "le16"}), b"a\0b\0c\0"),
        b""
    );
    // More than two NUL bytes between characters end a string.
    assert_eq!(
        run(
            "strings",
            json!({"encoding": "all", "min_length": 2}),
            b"ab\0\0\0cd"
        ),
        b"ab\x00\n\x00cd"
    );
}

#[test]
fn strings_match_types() {
    // Alphanumeric + punctuation (A) has no `#`; All printable chars has.
    assert_eq!(text("strings", json!({}), "abc#defgh~ijkl"), "defgh\nijkl");
    assert_eq!(
        text(
            "strings",
            json!({"match_type": "ascii_printable"}),
            "abc#defgh~ijkl\tmnop"
        ),
        "abc#defgh~ijkl\nmnop"
    );
    // Null-terminated: only a run followed by NUL, which is in the result.
    assert_eq!(
        run(
            "strings",
            json!({"match_type": "ascii_null_terminated"}),
            b"abcd\x00efgh\x01ijkl\x00"
        ),
        b"abcd\x00\nijkl\x00"
    );
    assert_eq!(
        run(
            "strings",
            json!({"match_type": "ascii_null_terminated", "encoding": "le16"}),
            b"a\0b\0c\0d\0\0\0w\0x\0y\0z\0!"
        ),
        b"a\0b\0c\0d\0\0"
    );
    // Unicode classes: letters, numbers, punctuation and separators; the
    // printable class adds marks and symbols.
    assert_eq!(
        text(
            "strings",
            json!({"match_type": "unicode_alnum"}),
            "naïve café ☕ ok"
        ),
        "naïve café "
    );
    assert_eq!(
        text(
            "strings",
            json!({"match_type": "unicode_printable"}),
            "naïve café ☕ ok\u{1}日本語のテキスト"
        ),
        "naïve café ☕ ok\n日本語のテキスト"
    );
    // The minimum counts characters, not bytes.
    let unicode = json!({"match_type": "unicode_printable"});
    assert_eq!(text("strings", unicode.clone(), "ééé"), "");
    assert_eq!(text("strings", unicode.clone(), "éééé"), "éééé");
    // HEXE differs: its Unicode classes cover every plane, so this is one
    // string of five characters. CyberChef's stop at U+FFFF and find nothing.
    assert_eq!(text("strings", unicode.clone(), "ab😀cd"), "ab😀cd");
    // Bytes that are not UTF-8 are in no Unicode class (CyberChef would read
    // them as Latin-1 letters).
    assert_eq!(run("strings", unicode, b"abcd\xFF\xE9efgh"), b"abcd\nefgh");
}

#[test]
fn strings_total_sort_and_unique() {
    let input = "delta\u{1}alpha\u{1}Bravo\u{1}alpha\u{1}ALPHA\u{1}{tail";
    let args = |total: bool, sort: bool, unique: bool| json!({"display_total": total, "sort": sort, "unique": unique});
    assert_eq!(
        text("strings", args(true, false, false), input),
        "Total found: 6\n\ndelta\nalpha\nBravo\nalpha\nALPHA\n{tail"
    );
    // Sorted by bytes without ASCII case; equal ones keep input order.
    // (CyberChef compares with the browser's locale, which puts `{` first.)
    assert_eq!(
        text("strings", args(false, true, false), input),
        "alpha\nalpha\nALPHA\nBravo\ndelta\n{tail"
    );
    // Unique compares byte for byte and keeps the first.
    assert_eq!(
        text("strings", args(false, false, true), input),
        "delta\nalpha\nBravo\nALPHA\n{tail"
    );
    assert_eq!(
        text("strings", args(true, true, true), input),
        "Total found: 5\n\nalpha\nALPHA\nBravo\ndelta\n{tail"
    );
    assert_eq!(
        text("strings", args(true, true, true), ""),
        "Total found: 0\n\n"
    );
}

#[test]
fn strings_argument_bounds_caps_and_cost() {
    assert_eq!(
        refusal("strings", json!({"min_length": 0})).key(),
        Some("min_length")
    );
    assert_eq!(
        refusal("strings", json!({"min_length": (1 << 20) + 1})).key(),
        Some("min_length")
    );
    // A large minimum costs nothing to build: the pattern does not grow.
    let op = build(
        "strings",
        json!({"min_length": 1 << 20, "match_type": "unicode_printable", "encoding": "all"}),
    );
    assert_eq!(op.apply(&[b'a'; 4096]).unwrap(), b"");
    for (sort, unique) in [(false, false), (true, false), (false, true), (true, true)] {
        for total in [false, true] {
            let op = build(
                "strings",
                json!({"sort": sort, "unique": unique, "display_total": total}),
            );
            assert_cap(op.as_ref(), b"delta\x01alpha\x01bravo\x01alpha");
        }
    }
    // Nothing is held unless the list is sorted or made unique; then the
    // slices are declared, by the most results the input can have.
    assert_eq!(build("strings", json!({})).cost(1 << 20).memory, 0);
    let sorted = build("strings", json!({"sort": true}));
    assert_eq!(sorted.cost(1 << 20).memory, ((1 << 20) / 4 + 1) * 16);
    assert!(sorted.cost(1 << 20).work > build("strings", json!({})).cost(1 << 20).work);
    let unique = build("strings", json!({"unique": true, "min_length": 16}));
    assert_eq!(unique.cost(1 << 20).memory, ((1 << 20) / 16 + 1) * 64);
}

/// The reference for the `unit+` rewrite: CyberChef's `unit{min,}` pattern
/// itself, which the `regex` crate can run for the ASCII classes.
fn strings_reference(encoding: &str, match_type: &str, min: usize, input: &[u8]) -> Vec<u8> {
    let class = if match_type == "ascii_alnum" {
        r#"[A-Za-z0-9/\-:.,_$%'"()<>= !\[\]{}@]"#
    } else {
        r"[\x20-\x7e]"
    };
    let unit = match encoding {
        "le16" => format!(r"(?:{class}\x00)"),
        "be16" => format!(r"(?:\x00{class})"),
        "all" => format!(r"(?:\x00?{class}\x00?)"),
        _ => class.to_owned(),
    };
    let end = if match_type == "ascii_null_terminated" {
        r"\x00"
    } else {
        ""
    };
    let regex = RegexBuilder::new(&format!("{unit}{{{min},}}{end}"))
        .unicode(false)
        .build()
        .expect("compiles");
    let found: Vec<&[u8]> = regex.find_iter(input).map(|m| m.as_bytes()).collect();
    found.join(&b'\n')
}

// ---- extract-ips ---------------------------------------------------------------

/// RFC 5737: the three IPv4 blocks reserved for documentation.
#[test]
fn ips_finds_the_rfc5737_documentation_addresses() {
    assert_eq!(
        text(
            "extract-ips",
            json!({}),
            "192.0.2.1, 198.51.100.7 and 203.0.113.255. Not 203.0.113.256."
        ),
        "192.0.2.1\n198.51.100.7\n203.0.113.255"
    );
}

/// RFC 4291 section 2.2 (the text forms and their examples) and RFC 5952
/// section 1 and 4 (the same addresses in lower case and shortened).
#[test]
fn ips_finds_the_ipv6_text_forms_of_rfc4291() {
    let six = json!({"ipv4": false, "ipv6": true});
    for address in [
        "ABCD:EF01:2345:6789:ABCD:EF01:2345:6789",
        "2001:DB8:0:0:8:800:200C:417A",
        "FF01:0:0:0:0:0:0:101",
        "0:0:0:0:0:0:0:1",
        "0:0:0:0:0:0:0:0",
        "2001:DB8::8:800:200C:417A",
        "FF01::101",
        "::1",
        "::",
        "2001:db8::1",
        "2001:db8:aaaa:bbbb:cccc:dddd:eeee:1",
        "2001:db8:0:0:1::1",
        "2001:db8::2:1",
        // `::` for one group: allowed by RFC 4291, not shortest by RFC 5952.
        "2001:db8:0:1:1:1:1::",
        "::db8:0:1:1:1:1:1",
        "1:2:3:4:5:6:7::",
        "1::",
    ] {
        assert_eq!(
            text("extract-ips", six.clone(), address),
            address,
            "{address}"
        );
        // In running text, at neither end of the input.
        assert_eq!(
            text(
                "extract-ips",
                six.clone(),
                &format!("from [{address}], port 80")
            ),
            address,
            "{address}"
        );
    }
}

#[test]
fn ips_reads_each_ipv6_address_on_its_own() {
    let six = |input: &str| text("extract-ips", json!({"ipv4": false, "ipv6": true}), input);
    // HEXE differs: CyberChef's pattern looks ahead over the whole line and
    // finds only `::2` here.
    assert_eq!(six("::1 ::2"), "::1\n::2");
    assert_eq!(
        six("a ::1, fe80::1%eth0 and 2001:db8::1."),
        "::1\nfe80::1\n2001:db8::1"
    );
    // A colon after the address, a label before it.
    assert_eq!(six("ping6: fe80::1: unreachable"), "fe80::1");
    assert_eq!(six("addr:fe80::1"), "fe80::1");
    // Not a piece of a longer run of groups. (CyberChef: `1:2:3:4:5:6:7:8:`
    // for nine groups, `bcde::1` for a group of five digits.)
    assert_eq!(six("1:2:3:4:5:6:7:8:9"), "");
    assert_eq!(six("1:2:3:4:5:6:7::8"), "");
    assert_eq!(six("abcde::1"), "");
    assert_eq!(six("::12345"), "");
    assert_eq!(six("12:34:56 00:1a:2b:3c:4d:5e"), "");
    // As in CyberChef, hex-looking text beside `::` is an address, and a
    // dotted tail is not read.
    assert_eq!(six("std::vector"), "d::");
    assert_eq!(six("::ffff:192.0.2.1"), "::ffff:192");
    // Both kinds: IPv4 is tried first at each place.
    assert_eq!(
        text(
            "extract-ips",
            json!({"ipv6": true}),
            "::1 10.0.0.1 2001:db8::1 1.2.3.4::"
        ),
        "::1\n10.0.0.1\n2001:db8::1\n1.2.3.4"
    );
}

#[test]
fn ips_ipv4_boundaries_are_cyberchefs() {
    let four = |input: &str| text("extract-ips", json!({}), input);
    // No digit before or after; anything else may touch the address.
    assert_eq!(four("a1.2.3.4b"), "1.2.3.4");
    assert_eq!(four("1.2.3.4"), "1.2.3.4");
    assert_eq!(four("x1.2.3.4567 1234.5.6.7 1.2.3.4.5"), "1.2.3.4");
    assert_eq!(
        four("1.2.3.4,5.6.7.8\n9.9.9.9"),
        "1.2.3.4\n5.6.7.8\n9.9.9.9"
    );
    // Decimal and octal parts do not mix.
    assert_eq!(
        four("010.1.1.1 010.01.01.01 08.8.8.8"),
        "010.01.01.01\n08.8.8.8"
    );
    // A very long line, and a very long run of digits.
    let many = "1.2.3.4 ".repeat(20_000);
    let out = four(&many);
    assert_eq!(out.len(), 20_000 * 8 - 1);
    assert_eq!(four(&format!("{}.2.3.4", "1".repeat(100_000))), "");
    assert_eq!(
        run("extract-ips", json!({}), b"\xFF1.2.3.4\xFF"),
        b"1.2.3.4"
    );
}

#[test]
fn ips_remove_local_total_sort_and_unique() {
    let input = "10.1.2.3 192.168.1.1 172.16.0.1 172.31.9.9 172.32.0.1 127.0.0.1 8.8.8.8 172.15.0.1 010.1.1.1";
    assert_eq!(
        text("extract-ips", json!({"remove_local": true}), input),
        "172.32.0.1\n8.8.8.8\n172.15.0.1"
    );
    // Sorted by number: each part is read as decimal, as CyberChef does
    // (so `010` is ten). Other results follow the dotted ones.
    let mixed = "10.0.0.2 9.9.9.9 fe80::1 010.010.010.010 10.0.0.2 ::1 9.10.0.0";
    let args = |total: bool, sort: bool, unique: bool| json!({"ipv6": true, "display_total": total, "sort": sort, "unique": unique});
    assert_eq!(
        text("extract-ips", args(false, true, false), mixed),
        "9.9.9.9\n9.10.0.0\n10.0.0.2\n10.0.0.2\n010.010.010.010\n::1\nfe80::1"
    );
    assert_eq!(
        text("extract-ips", args(true, true, true), mixed),
        "Total found: 6\n\n9.9.9.9\n9.10.0.0\n10.0.0.2\n010.010.010.010\n::1\nfe80::1"
    );
    assert_eq!(
        text("extract-ips", args(true, false, true), mixed),
        "Total found: 6\n\n10.0.0.2\n9.9.9.9\nfe80::1\n010.010.010.010\n::1\n9.10.0.0"
    );
    // With neither kind CyberChef returns nothing, not even the total.
    assert_eq!(
        text(
            "extract-ips",
            json!({"ipv4": false, "display_total": true}),
            "1.2.3.4"
        ),
        ""
    );
    assert_eq!(
        text("extract-ips", json!({"display_total": true}), "none"),
        "Total found: 0\n\n"
    );
}

#[test]
fn ips_caps_and_cost() {
    for (sort, unique, total) in [
        (false, false, false),
        (true, true, true),
        (false, true, false),
    ] {
        let op = build(
            "extract-ips",
            json!({"ipv6": true, "sort": sort, "unique": unique, "display_total": total}),
        );
        assert_cap(op.as_ref(), b"1.2.3.4 ::1 5.6.7.8");
    }
    assert_eq!(build("extract-ips", json!({})).cost(1 << 20).memory, 0);
    let four = build("extract-ips", json!({"sort": true}));
    assert_eq!(four.cost(7000).memory, 1001 * 16);
    let both = build("extract-ips", json!({"sort": true, "ipv6": true}));
    assert_eq!(both.cost(7000).memory, 3501 * 16);
    // The IPv6 pattern is longer, and the scan is charged by its size.
    assert!(both.cost(1 << 20).work > four.cost(1 << 20).work);
}

// ---- extract-emails ------------------------------------------------------------

/// RFC 3696 section 3: the examples of valid addresses. Those with a space
/// or an escaped character in the local part are outside CyberChef's
/// pattern, which finds the part after them.
#[test]
fn emails_finds_the_rfc3696_examples() {
    let found = |input: &str| text("extract-emails", json!({}), input);
    for address in [
        "Abc@example.com",
        "\"Abc@def\"@example.com",
        "customer/department=shipping@example.com",
        "$A12345@example.com",
        "!def!xyz%abc@example.com",
        "_somename@example.com",
        "user+mailbox@example.com",
    ] {
        assert_eq!(found(address), address);
        assert_eq!(found(&format!("To: <{address}>, cc: nobody")), address);
    }
    assert_eq!(found(r"Fred\ Bloggs@example.com"), "Bloggs@example.com");
    assert_eq!(found("\"Fred Bloggs\"@example.com"), "");
    assert_eq!(found(r"Abc\@def@example.com"), "def@example.com");
}

#[test]
fn emails_edges() {
    let found = |input: &[u8]| run("extract-emails", json!({}), input);
    // Next to each other, and at both ends of the input.
    assert_eq!(found(b"a@b.cc,c@d.ee;e@f.gg"), b"a@b.cc\nc@d.ee\ne@f.gg");
    // A dot cannot start or end either side.
    assert_eq!(found(b".a.b.@c.dd."), b"");
    assert_eq!(found(b".a.b@c.dd."), b"a.b@c.dd");
    assert_eq!(found(b"a@b a@b. a@-b.cc a@b-.cc"), b"");
    // Two `@`: the first that has a local part before it and a domain after.
    assert_eq!(found(b"a@b@c.dd"), b"b@c.dd");
    // A byte that is not UTF-8 ends an address (CyberChef would read it as
    // U+FFFD and keep going).
    assert_eq!(found(b"a@b.cc\xFFd x\xFFy@z.org"), b"a@b.cc\ny@z.org");
    // Characters above U+FFFF are not address characters, as in CyberChef.
    assert_eq!(found("a😀b@c.dd".as_bytes()), b"b@c.dd");
    // A very long line.
    let line = format!("{}@example.com", "a".repeat(200_000));
    assert_eq!(found(line.as_bytes()), line.as_bytes());
}

#[test]
fn emails_total_sort_unique_caps_and_cost() {
    let input = "zed@example.com Amy@example.com amy@example.com zed@example.com";
    let args = |total: bool, sort: bool, unique: bool| json!({"display_total": total, "sort": sort, "unique": unique});
    assert_eq!(
        text("extract-emails", args(true, true, false), input),
        "Total found: 4\n\nAmy@example.com\namy@example.com\nzed@example.com\nzed@example.com"
    );
    assert_eq!(
        text("extract-emails", args(true, true, true), input),
        "Total found: 3\n\nAmy@example.com\namy@example.com\nzed@example.com"
    );
    for (sort, unique) in [(false, false), (true, true)] {
        let op = build("extract-emails", args(true, sort, unique));
        assert_cap(op.as_ref(), input.as_bytes());
    }
    assert_eq!(build("extract-emails", json!({})).cost(1 << 20).memory, 0);
    let unique = build("extract-emails", json!({"unique": true}));
    assert_eq!(unique.cost(5000).memory, 1001 * 64);
}

// ---- extract-urls --------------------------------------------------------------

/// RFC 3986 section 1.1.2: the example URIs. CyberChef's pattern wants
/// `://` and a dotted host of names, so the `ldap` example (a bracketed
/// IPv6 host), `mailto`, `news`, `tel` and `urn` are not URLs to it.
#[test]
fn urls_finds_the_rfc3986_examples() {
    let examples = "ftp://ftp.is.co.za/rfc/rfc1808.txt\n\
                    http://www.ietf.org/rfc/rfc2396.txt\n\
                    ldap://[2001:db8::7]/c=GB?objectClass?one\n\
                    mailto:John.Doe@example.com\n\
                    news:comp.infosystems.www.servers.unix\n\
                    tel:+1-816-555-1212\n\
                    telnet://192.0.2.16:80/\n\
                    urn:oasis:names:specification:docbook:dtd:xml:4.1.2";
    assert_eq!(
        text("extract-urls", json!({}), examples),
        "ftp://ftp.is.co.za/rfc/rfc1808.txt\nhttp://www.ietf.org/rfc/rfc2396.txt\ntelnet://192.0.2.16:80/"
    );
}

#[test]
fn urls_edges() {
    let found =
        |input: &[u8]| String::from_utf8_lossy(&run("extract-urls", json!({}), input)).into_owned();
    // Punctuation ends a sentence, not a URL; inside a path it stays.
    assert_eq!(
        found(b"See http://a.example/x.html. Or https://b.example/y?z=1&w=2, or ftp://c.example!"),
        "http://a.example/x.html\nhttps://b.example/y?z=1&w=2\nftp://c.example"
    );
    assert_eq!(
        found(b"<a href=\"http://a.example/x\">x</a> [http://b.example/y] {http://c.example/z}"),
        "http://a.example/x\nhttp://b.example/y\nhttp://c.example/z"
    );
    // A second URL right after a path is part of that path.
    assert_eq!(
        found(b"http://a.example/http://b.example/"),
        "http://a.example/http://b.example/"
    );
    assert_eq!(
        found(b"http://a.examplehttp://b.example"),
        "http://a.examplehttp"
    );
    // The host is ASCII names; a path may hold characters from U+0100 up,
    // but none from U+007F to U+00FF and no white space.
    assert_eq!(
        found("http://a.example/日本語/é http://münchen.example/".as_bytes()),
        "http://a.example/日本語/"
    );
    assert_eq!(
        found("http://a.example/x\u{a0}y".as_bytes()),
        "http://a.example/x"
    );
    // A byte that is not UTF-8 ends a URL (CyberChef would read U+FFFD and
    // keep going).
    assert_eq!(found(b"http://a.example/x\xFFy"), "http://a.example/x");
    // No scheme, no dot in the host, no host: not a URL.
    assert_eq!(
        found(b"www.example.com //a.example http://localhost/ http:///x"),
        ""
    );
    // A port needs digits; without them the URL ends at the host.
    assert_eq!(
        found(b"http://a.example:8080/x http://b.example:/y"),
        "http://a.example:8080/x\nhttp://b.example"
    );
    let long = format!("http://a.example/{}", "p/".repeat(100_000));
    assert_eq!(found(long.as_bytes()), long);
}

#[test]
fn urls_total_sort_unique_and_caps() {
    let input = "http://b.example/ HTTP://A.example/ http://b.example/";
    let args = |total: bool, sort: bool, unique: bool| json!({"display_total": total, "sort": sort, "unique": unique});
    assert_eq!(
        text("extract-urls", args(true, true, true), input),
        "Total found: 2\n\nHTTP://A.example/\nhttp://b.example/"
    );
    assert_eq!(
        text("extract-urls", args(false, true, false), input),
        "HTTP://A.example/\nhttp://b.example/\nhttp://b.example/"
    );
    for (sort, unique) in [(false, false), (true, false), (true, true)] {
        let op = build("extract-urls", args(true, sort, unique));
        assert_cap(op.as_ref(), input.as_bytes());
    }
    assert_eq!(
        build("extract-urls", json!({"sort": true}))
            .cost(7000)
            .memory,
        1001 * 16
    );
}

// ---- extract-domains -----------------------------------------------------------

/// RFC 2606 (the reserved example names), RFC 3492 section 7.1 with RFC 5890
/// (an A-label starts with `xn--`), and RFC 1035 section 2.3.4 (a label has
/// at most 63 octets).
#[test]
fn domains_follow_rfc2606_names_and_the_rfc1035_label_limit() {
    let found = |input: &str| text("extract-domains", json!({}), input);
    assert_eq!(
        found("example.com, www.example.org; mail.example.net. localhost invalid"),
        "example.com\nwww.example.org\nmail.example.net"
    );
    // A top-level name is letters only, so one that is itself an A-label is
    // cut at its first hyphen, as in CyberChef.
    assert_eq!(
        found("xn--bcher-kva.example XN--MGBH0FB.XN--KGBECHTV"),
        "xn--bcher-kva.example\nXN--MGBH0FB.XN"
    );
    let ok = "a".repeat(63);
    let long = "a".repeat(64);
    assert_eq!(
        found(&format!("{ok}.example.com")),
        format!("{ok}.example.com")
    );
    // A label of 64: the name starts after it.
    assert_eq!(found(&format!("{long}.example.com")), "example.com");
    assert_eq!(found(&format!("www.{long}.example.com")), "example.com");
    // A word boundary also follows a hyphen, so the end of a label that is
    // too long can start a name when what is left fits.
    assert_eq!(found(&format!("{long}-b.example.com")), "b.example.com");
    assert_eq!(found(&format!("www.example.{long}.org")), "www.example");
    // The top-level name is letters only, 2 to 63 of them.
    assert_eq!(found(&format!("a.{ok}")), format!("a.{}", "a".repeat(63)));
    assert_eq!(found(&format!("a.{long} a.b a.b1 a.bc1")), "");
}

#[test]
fn domains_edges_are_cyberchefs() {
    let found = |input: &[u8]| {
        String::from_utf8_lossy(&run("extract-domains", json!({}), input)).into_owned()
    };
    // No list of top-level names: a file name is a domain to this pattern.
    assert_eq!(
        found(b"see report.pdf at https://www.example.com/a/b.html"),
        "report.pdf\nwww.example.com\nb.html"
    );
    // Hyphens: single, inside a label.
    assert_eq!(
        found(b"a-b.example -a.example a-.example a--b.example"),
        "a-b.example\na.example\nb.example"
    );
    // When the last part cannot be a top-level name, the one before it is
    // tried, and it may end at a hyphen.
    assert_eq!(
        found(b"www.example.123 www.foo-bar.123 a.b.c"),
        "www.example\nwww.foo"
    );
    // An underscore is a word character: no name starts or ends beside it.
    assert_eq!(
        found(b"_dmarc.example.com a_b.example.com x.example_"),
        "example.com\nexample.com"
    );
    assert_eq!(
        String::from_utf8_lossy(&run(
            "extract-domains",
            json!({"underscore": true}),
            b"_dmarc.example.com a_b.example.com x._tcp"
        )),
        "_dmarc.example.com\na_b.example.com"
    );
    // Any other byte ends a name, UTF-8 or not.
    assert_eq!(
        found("bücher.example a.example\u{e9}".as_bytes()),
        "cher.example\na.example"
    );
    assert_eq!(
        found(b"\xFFa.example\xFF.b.example"),
        "a.example\nb.example"
    );
    // Next to each other and at both ends of the input.
    assert_eq!(found(b"a.bc/d.ef"), "a.bc\nd.ef");
    // A very long line of labels, none of which can end a name.
    assert_eq!(found("1.".repeat(100_000).as_bytes()), "");
    let chain = format!("{}com", "a.".repeat(50_000));
    assert_eq!(found(chain.as_bytes()), chain);
}

#[test]
fn domains_total_sort_unique_caps_and_cost() {
    let input = "b.example A.example b.example";
    let args = |total: bool, sort: bool, unique: bool| json!({"display_total": total, "sort": sort, "unique": unique});
    assert_eq!(
        text("extract-domains", args(true, true, true), input),
        "Total found: 2\n\nA.example\nb.example"
    );
    for (sort, unique) in [(false, false), (true, false), (false, true)] {
        let op = build("extract-domains", args(true, sort, unique));
        assert_cap(op.as_ref(), input.as_bytes());
    }
    // The hand walk for labels that are too long is charged with the scan.
    let op = build("extract-domains", json!({}));
    assert_eq!(op.cost(64 * 1024).work, 1025 + 1025 * 32);
    assert_eq!(op.cost(0).work, 33);
    assert_eq!(
        build("extract-domains", json!({"sort": true}))
            .cost(4000)
            .memory,
        1001 * 16
    );
}

/// The whole input walked by hand, as [`domains::walk`] reads CyberChef's
/// pattern.
fn domains_by_hand(input: &[u8], underscore: bool) -> Vec<u8> {
    let mut found: Vec<&[u8]> = Vec::new();
    domains::walk(input, underscore, &OpCx::capped(usize::MAX), &mut |s, e| {
        found.push(&input[s..e]);
        Ok(())
    })
    .expect("no cap, never cancelled");
    found.join(&b'\n')
}

// ---- extract-hashes ------------------------------------------------------------

/// The digests of "abc": RFC 1321 appendix A.5 (MD5) and FIPS 180-4's
/// examples (SHA-1, SHA-256, SHA-512), as they stand in a listing.
const DIGESTS: &str = "MD5 (\"abc\") = 900150983cd24fb0d6963f7d28e17f72\n\
     SHA-1: a9993e364706816aba3e25717850c26c9cd0d89d\n\
     sha256=ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad;\n\
     ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
     2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f  abc.txt\n";

#[test]
fn hashes_finds_the_published_digests_by_length() {
    let of = |length: u32| text("extract-hashes", json!({"length": length}), DIGESTS);
    assert_eq!(of(32), "900150983cd24fb0d6963f7d28e17f72");
    // SHA-1 is the default length.
    assert_eq!(
        text("extract-hashes", json!({}), DIGESTS),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        of(64),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(of(128).len(), 128);
    assert_eq!(of(56), "");
    // All hashes: length by length (the one-digit word `5` of "MD5" is not
    // a word of its own; the `1` of "SHA-1" is).
    assert_eq!(
        text(
            "extract-hashes",
            json!({"all_hashes": true, "display_total": true}),
            DIGESTS
        ),
        format!(
            "Total Results: 5\n\n1\n{}\n{}\n{}\n{}",
            of(32),
            of(40),
            of(64),
            of(128)
        )
    );
    assert_eq!(hashes::ALL_LENGTHS.len(), 14);
}

#[test]
fn hashes_are_whole_lower_case_hex_words() {
    let md5 = "900150983cd24fb0d6963f7d28e17f72";
    let found = |input: &str| text("extract-hashes", json!({"length": 32}), input);
    // At both ends of the input, and beside punctuation.
    assert_eq!(found(md5), md5);
    assert_eq!(
        found(&format!("({md5}) -{md5}- {md5}:{md5}")),
        [md5; 4].join("\n")
    );
    // Not inside a longer word: a letter, a digit or `_` beside it.
    assert_eq!(found(&format!("x{md5} {md5}0 _{md5} {md5}g")), "");
    // Upper case is not found, as in CyberChef.
    assert_eq!(found(&md5.to_uppercase()), "");
    // A byte that is not ASCII is no word character.
    assert_eq!(
        run(
            "extract-hashes",
            json!({"length": 4}),
            b"\xFFbeef\xFF\xC3\xA9cafe"
        ),
        b"beef\ncafe"
    );
    assert_eq!(
        text("extract-hashes", json!({"display_total": true}), "no hash"),
        "Total Results: 0\n\n"
    );
    // A very long line of words of the wrong length.
    assert_eq!(found(&"abcdef ".repeat(50_000)), "");
}

#[test]
fn hashes_argument_bounds_caps_and_cost() {
    assert_eq!(
        refusal("extract-hashes", json!({"length": 0})).key(),
        Some("length")
    );
    assert_eq!(
        refusal("extract-hashes", json!({"length": 1025})).key(),
        Some("length")
    );
    let longest = build("extract-hashes", json!({"length": 1024}));
    let word = "ab".repeat(512);
    assert_eq!(longest.apply(word.as_bytes()).unwrap(), word.as_bytes());
    for (all, total) in [(false, false), (false, true), (true, true)] {
        let op = build(
            "extract-hashes",
            json!({"all_hashes": all, "display_total": total}),
        );
        assert_cap(
            op.as_ref(),
            format!("{} ab {}", "a".repeat(40), "b".repeat(40)).as_bytes(),
        );
    }
    // All hashes scans once per length.
    let one = build("extract-hashes", json!({})).cost(64 * 1024);
    let all = build("extract-hashes", json!({"all_hashes": true})).cost(64 * 1024);
    assert_eq!((one.work, one.memory), (1025, 0));
    assert_eq!((all.work, all.memory), (1025 * 14, 0));
}

// ---- every extractor -----------------------------------------------------------

#[test]
fn every_extractor_is_registered_in_the_order_of_the_design() {
    let ids: Vec<&str> = CATALOG.iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        [
            "regex",
            "strings",
            "extract-ips",
            "extract-emails",
            "extract-urls",
            "extract-domains",
            "extract-hashes",
            "magic"
        ]
    );
    // CyberChef's names resolve.
    for (name, id) in [
        ("Regular expression", "regex"),
        ("Strings", "strings"),
        ("Extract IP addresses", "extract-ips"),
        ("Extract email addresses", "extract-emails"),
        ("Extract URLs", "extract-urls"),
        ("Extract domains", "extract-domains"),
        ("Extract hashes", "extract-hashes"),
    ] {
        assert_eq!(crate::ops::resolve_builtin(name).map(|s| s.id), Some(id));
    }
    // No extractor has a secret, and each says what input that is not UTF-8
    // does.
    for spec in CATALOG {
        assert!(spec.args.iter().all(|a| !a.secret), "{}", spec.id);
        assert!(
            spec.description.contains("bytes"),
            "{}: say what non-UTF-8 input does",
            spec.id
        );
    }
}

/// HEXE's own patterns keep to the cap a pattern from a person has, and
/// compile within the size limit with either address kind and every preset.
#[test]
fn built_in_patterns_are_within_the_pattern_cap() {
    for pattern in [
        patterns::ipv4(),
        patterns::ipv6(false),
        patterns::ipv6(true),
        patterns::email("A-Za-z"),
        patterns::url(true),
        domains::candidate_pattern(true),
    ] {
        assert!(
            pattern.len() <= crate::ops::MAX_PATTERN,
            "{}",
            pattern.len()
        );
    }
    for (id, args) in [
        ("extract-ips", json!({"ipv6": true})),
        ("extract-ips", json!({"ipv4": false, "ipv6": true})),
        ("extract-domains", json!({"underscore": true})),
        ("extract-hashes", json!({"all_hashes": true})),
    ] {
        assert!(
            (lookup(id).expect("registered").build)(&args).is_ok(),
            "{id}"
        );
    }
    for encoding in ["single_byte", "le16", "be16", "all"] {
        for match_type in [
            "ascii_alnum",
            "ascii_printable",
            "ascii_null_terminated",
            "unicode_alnum",
            "unicode_printable",
            "unicode_null_terminated",
        ] {
            let args = json!({"encoding": encoding, "match_type": match_type});
            assert!((lookup("strings").expect("registered").build)(&args).is_ok());
        }
    }
}

/// Arguments that make each extractor find something in [`BUSY`].
fn busy_args() -> Vec<(&'static str, Value)> {
    vec![
        (
            "regex",
            json!({"pattern": "[a-z]+", "output": "list_matches_groups"}),
        ),
        (
            "regex",
            json!({"pattern": "a", "output": "highlight", "display_total": true}),
        ),
        ("strings", json!({"sort": true})),
        ("extract-ips", json!({"ipv6": true, "unique": true})),
        ("extract-emails", json!({})),
        ("extract-urls", json!({"sort": true, "unique": true})),
        ("extract-domains", json!({})),
        ("extract-hashes", json!({"all_hashes": true})),
    ]
}

const BUSY: &str = "mail a@b.example from 192.0.2.1 or ::1 via http://www.example.org/x \
                    d41d8cd98f00b204e9800998ecf8427e ";

#[test]
fn every_extractor_stops_when_the_run_is_cancelled_or_out_of_time() {
    let input = BUSY.repeat(4);
    let cancelled = AtomicBool::new(true);
    let never = AtomicBool::new(false);
    for (id, args) in busy_args() {
        let op = build(id, args);
        assert!(!op.apply(input.as_bytes()).unwrap().is_empty(), "{id}");
        let cx = OpCx {
            limit: usize::MAX,
            cancel: &cancelled,
            deadline: None,
            memory: crate::ops::NO_MEMORY_BUDGET,
        };
        assert_eq!(
            op.run(input.as_bytes(), &cx),
            Err(OpError::Cancelled),
            "{id}"
        );
        let cx = OpCx {
            limit: usize::MAX,
            cancel: &never,
            deadline: Some(std::time::Instant::now()),
            memory: crate::ops::NO_MEMORY_BUDGET,
        };
        assert_eq!(
            op.run(input.as_bytes(), &cx),
            Err(OpError::TimedOut),
            "{id}"
        );
    }
}

#[test]
fn every_extractor_costs_little_to_build_and_more_with_more_input() {
    // Magic declares its whole search budget up front (design §16).
    for spec in CATALOG.iter().filter(|s| s.id != "magic") {
        let op = (spec.build)(&json!({})).expect("defaults build");
        // The part that does not depend on the input fits every profile.
        let floor = op.cost(0);
        assert!(
            floor.work <= 64 && floor.memory <= 64,
            "{}: {floor:?}",
            spec.id
        );
        assert!(op.cost(1 << 20).work >= (1 << 20) / 64, "{}", spec.id);
        assert!(op.cost(1 << 24).work > op.cost(1 << 20).work, "{}", spec.id);
    }
}

#[test]
fn a_list_is_refused_as_soon_as_it_passes_the_cap() {
    // 200,000 results of 8 bytes each: far over the cap, in either way of
    // building the list. Nothing near that size is ever collected.
    let input = "1.2.3.4 ".repeat(200_000);
    let words: String = (0..200_000).map(|i| format!("w{i:06}\u{1}")).collect();
    for args in [
        json!({}),
        json!({"sort": true}),
        json!({"unique": true, "sort": true}),
    ] {
        let op = build("strings", args.clone());
        assert_eq!(
            op.apply_within(words.as_bytes(), 1000),
            Err(OpError::OutputTooLarge { limit: 1000 }),
            "{args}"
        );
    }
    // Unique: what is dropped does not count against the cap.
    let op = build(
        "extract-ips",
        json!({"unique": true, "display_total": true}),
    );
    assert_eq!(
        op.apply_within(input.as_bytes(), 32).unwrap(),
        b"Total found: 1\n\n1.2.3.4"
    );
    let op = build("extract-ips", json!({"sort": true}));
    assert_eq!(
        op.apply_within(input.as_bytes(), 32),
        Err(OpError::OutputTooLarge { limit: 32 })
    );
}

// ---- properties ----------------------------------------------------------------

/// Valid arguments for `spec`: each key present or not, each value from its
/// spec. A pattern is a valid one more often than not.
fn arguments(spec: &'static OpSpec) -> BoxedStrategy<Value> {
    let fields: Vec<BoxedStrategy<Option<(String, Value)>>> = spec
        .args
        .iter()
        .map(|a| {
            let key = a.key.to_owned();
            let value: BoxedStrategy<Value> = match a.kind {
                ArgKind::Bool { .. } => any::<bool>().prop_map(Value::Bool).boxed(),
                ArgKind::Choice { choices, .. } => prop::sample::select(choices)
                    .prop_map(|c| Value::String(c.value.to_owned()))
                    .boxed(),
                ArgKind::Text { .. } => prop_oneof![
                    prop::sample::select(vec![
                        "",
                        "a*",
                        "(a)|(b)",
                        r"\w+",
                        ".",
                        r"(?-u:[\x00-\xff])",
                        "^",
                        "$",
                        r"\b",
                        r"(\d+)\.(\d+)?",
                        "[^a]*",
                        r"\pL+",
                        "(?m)^.*$",
                        "é|\\x00",
                    ])
                    .prop_map(str::to_owned),
                    "[a-c().|*+?\\\\^$\\[\\]{}0-9]{0,8}",
                ]
                .prop_map(Value::String)
                .boxed(),
                ArgKind::Int { min, max, .. } => {
                    prop_oneof![min..=(min + 6).min(max), min..=max, Just(max)]
                        .prop_map(|n| Value::Number(n.into()))
                        .boxed()
                }
                ArgKind::Bytes { .. } | ArgKind::Toggle { .. } => Just(a.default_value()).boxed(),
                // The PC2 kinds: no built-in operation declares one.
                ArgKind::Float { .. }
                | ArgKind::Path { .. }
                | ArgKind::List { .. }
                | ArgKind::Map { .. } => Just(a.default_value()).boxed(),
            };
            prop::option::of(value.prop_map(move |v| (key.clone(), v))).boxed()
        })
        .collect();
    fields
        .prop_map(|kv| Value::Object(kv.into_iter().flatten().collect()))
        .boxed()
}

/// Bytes that look like what the extractors look for, and bytes that do not.
fn haystack() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        prop::sample::select(vec![
            "1.2.3.4",
            "010.01.1.1",
            "256",
            "::",
            "::1",
            "fe80::1",
            "1:2:3:4:5:6:7:8",
            ":",
            ".",
            "a@b.cc",
            "\"q\"@[1.2.3.4]",
            "@",
            "http://a.example/x?y",
            "://",
            "ftp",
            "xn--a",
            "example.com",
            "-",
            "_",
            "d41d8cd98f00b204e9800998ecf8427e",
            "abcd",
            "é",
            "日本",
            "😀",
            " ",
            "\n",
            "\0",
            "a\0b\0c\0d\0",
            "\0\0",
            "A",
            "9",
            "/",
            "!",
        ])
        .prop_map(|s| s.as_bytes().to_vec()),
        prop::collection::vec(any::<u8>(), 0..6),
        "[a-f0-9]{1,40}".prop_map(String::into_bytes),
        "[a-z0-9-]{60,66}".prop_map(String::into_bytes),
    ];
    prop::collection::vec(piece, 0..12).prop_map(|pieces| pieces.concat())
}

fn spec_and_arguments() -> impl Strategy<Value = (&'static OpSpec, Value)> {
    prop::sample::select(CATALOG.iter().collect::<Vec<_>>())
        .prop_flat_map(|spec| (Just(spec), arguments(spec)))
}

/// Names made of the label characters, with labels around the 63 limit.
fn names() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        prop::sample::select(vec![
            "a", "ab", "com", "xn--", "XN--a", "-", "--", ".", ".", ".", "_", " ", "1", "a-b", "é",
        ])
        .prop_map(str::to_owned),
        "[a-z]{61,65}",
        "(x-){30,33}",
    ];
    prop::collection::vec(piece, 0..14).prop_map(|pieces| pieces.concat().into_bytes())
}

proptest! {
    /// Arbitrary bytes and arbitrary valid arguments: no panic, the output
    /// within the cap, and the same answer every time.
    #[test]
    fn extractors_never_panic_and_respect_the_cap(
        (spec, args) in spec_and_arguments(),
        input in haystack(),
        limit in 0usize..200,
    ) {
        match (spec.build)(&args) {
            Ok(op) => {
                let whole = op.apply(&input);
                prop_assert_eq!(&whole, &op.apply(&input), "{} is not deterministic", spec.id);
                match op.apply_within(&input, limit) {
                    Ok(out) => {
                        prop_assert!(out.len() <= limit, "{}", spec.id);
                        prop_assert_eq!(Ok(out), whole, "{}", spec.id);
                    }
                    Err(e) => {
                        prop_assert_eq!(e, OpError::OutputTooLarge { limit }, "{}", spec.id);
                        prop_assert!(whole.is_ok_and(|out| out.len() > limit), "{}", spec.id);
                    }
                }
                let _ = op.warning();
                let _ = op.cost(input.len());
            }
            // Only a pattern a person wrote can be refused, and the error
            // says which argument it is.
            Err(e) => {
                prop_assert_eq!(spec.id, "regex", "{}", e);
                prop_assert_eq!(e.key(), Some("pattern"));
            }
        }
        let _ = spec.summarize(&args);
    }

    /// `unit+` and a length check find what CyberChef's `unit{min,}` finds.
    #[test]
    fn strings_finds_what_the_counted_pattern_finds(
        pieces in prop::collection::vec(
            prop::sample::select(vec!["a", "b", "#", "\0", "\0", "\x01", "ab", "a\0", "\0a", "~", " "]),
            0..40,
        ),
        encoding in prop::sample::select(vec!["single_byte", "le16", "be16", "all"]),
        match_type in prop::sample::select(vec!["ascii_alnum", "ascii_printable", "ascii_null_terminated"]),
        min in 1usize..7,
    ) {
        let input = pieces.concat().into_bytes();
        let got = run(
            "strings",
            json!({"encoding": encoding, "match_type": match_type, "min_length": min}),
            &input,
        );
        prop_assert_eq!(got, strings_reference(encoding, match_type, min, &input));
    }

    /// The candidates of the plain pattern, resolved by hand where a label is
    /// too long, are what the hand walk finds over the whole input.
    #[test]
    fn domains_two_steps_equal_the_hand_walk(input in names(), underscore: bool) {
        let got = run("extract-domains", json!({"underscore": underscore}), &input);
        prop_assert_eq!(got, domains_by_hand(&input, underscore));
    }

    /// Where no run of label characters is longer than 63, the 63-character
    /// rule changes nothing: the hand walk finds what the plain pattern finds.
    #[test]
    fn domains_hand_walk_equals_the_pattern_without_long_labels(
        pieces in prop::collection::vec(
            prop::sample::select(vec![
                "a", "ab", "com", "xn--", "XN--a", "-", "--", ".", ".", ".", "_", " ", "1", "a-b", "é", "org9",
            ]),
            0..12,
        ),
        underscore: bool,
    ) {
        let input = pieces.concat().into_bytes();
        let regex = RegexBuilder::new(&domains::candidate_pattern(underscore))
            .unicode(false)
            .build()
            .expect("compiles");
        let found: Vec<&[u8]> = regex.find_iter(&input).map(|m| m.as_bytes()).collect();
        prop_assert_eq!(domains_by_hand(&input, underscore), found.join(&b'\n'));
    }

    /// Sorting and unique are deterministic and agree with each other: the
    /// unique sorted list is the sorted list without repeats.
    #[test]
    fn sort_and_unique_agree(input in haystack(), id in prop::sample::select(vec![
        "strings", "extract-ips", "extract-emails", "extract-urls", "extract-domains",
    ])) {
        let lines = |args: Value| -> Vec<Vec<u8>> {
            let out = run(id, args, &input);
            if out.is_empty() { Vec::new() } else { out.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect() }
        };
        // `strings` results may hold a line break only in the Unicode
        // classes; the default class has none.
        let sorted = lines(json!({"sort": true}));
        let mut deduped = sorted.clone();
        let mut seen = std::collections::HashSet::new();
        deduped.retain(|line| seen.insert(line.clone()));
        prop_assert_eq!(lines(json!({"sort": true, "unique": true})), deduped);
        let mut plain = lines(json!({}));
        prop_assert_eq!(plain.len(), sorted.len());
        plain.sort();
        let mut resorted = sorted;
        resorted.sort();
        prop_assert_eq!(plain, resorted);
    }
}
