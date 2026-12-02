//! Tests for the Tier-1 utilities (TX-T4): Filter, Sort, Unique, Reverse,
//! Head, Tail, Split, Remove whitespace, Remove null bytes, Pad lines,
//! Count occurrences and Diff.
//!
//! No standard specifies these utilities, so the reference is CyberChef:
//! its own test pairs are quoted in `ops/testdata/cyberchef/text.toml` and
//! run by [`cyberchef_text_test_pairs`]. Where upstream has no pair for an
//! operation the expected bytes were worked out by hand from CyberChef's
//! documented behaviour, and every deliberate difference says so in its
//! test.

use std::sync::atomic::AtomicBool;

use proptest::prelude::*;
use serde_json::{json, Value};

use super::lines::{char_len, Splitter};
use crate::ops::{
    lookup, ArgsError, ByteFormat, Cost, OpCx, OpError, OpRegistry, Operation, MAX_PATTERN,
};
use crate::recipe::{op_from_toml_table, Profile, Recipe, RecipeOp, RunLimits, RunStatus};

/// Cases in `testdata/cyberchef/text.toml`.
const CYBERCHEF_CASES: usize = 27;

fn op(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn bytes(id: &str, args: Value, input: &[u8]) -> Vec<u8> {
    op(id, args)
        .apply(input)
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn run_err(id: &str, args: Value, input: &[u8]) -> OpError {
    op(id, args).apply(input).expect_err("refused")
}

fn build_err(id: &str, args: Value) -> ArgsError {
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

/// Runs `f` with a run context whose cancel flag is already set.
fn cancelled<T>(f: impl FnOnce(&OpCx<'_>) -> T) -> T {
    let flag = AtomicBool::new(true);
    f(&OpCx {
        limit: usize::MAX,
        cancel: &flag,
        deadline: None,
        memory: crate::ops::NO_MEMORY_BUDGET,
    })
}

/// The items of `input` on `delimiter`, as the operations split them.
fn items<'a>(input: &'a [u8], delimiter: &[u8]) -> Vec<&'a [u8]> {
    let splitter = Splitter::new(delimiter);
    let ranges: Vec<_> = splitter.items(input).collect();
    ranges.into_iter().map(|r| &input[r]).collect()
}

#[test]
fn cyberchef_text_test_pairs() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/text.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), CYBERCHEF_CASES);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let mut recipe = Recipe::new("case");
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            recipe.operations.push(
                op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"),
            );
        }
        let out = recipe
            .build(OpRegistry::builtin(), Profile::Workbench)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .run(
                case["input"].as_str().expect("input").as_bytes(),
                &RunLimits::default(),
            );
        assert_eq!(out.status, RunStatus::Ran, "{name}");
        // A deliberate difference carries hexe's answer and says why.
        let want = match case.get("hexe") {
            Some(hexe) => {
                assert!(case.get("why").is_some(), "{name}: say why");
                assert_ne!(hexe, &case["expected"], "{name}: not a difference");
                hexe.as_str().expect("text")
            }
            None => case["expected"].as_str().expect("expected"),
        };
        assert_eq!(String::from_utf8_lossy(&out.output), want, "{name}");
    }
}

#[test]
fn splitter_is_byte_exact() {
    assert_eq!(items(b"a,b,,c", b","), [&b"a"[..], b"b", b"", b"c"]);
    // One empty item for an empty input, as JavaScript's "".split(",").
    assert_eq!(items(b"", b","), [b""]);
    // Occurrences are found left to right and never overlap.
    assert_eq!(items(b"aaaa", b"aa"), [&b""[..], b"", b""]);
    assert_eq!(items(b"aaa", b"aa"), [&b""[..], b"a"]);
    // An empty delimiter: characters; a stray byte is one of its own.
    assert_eq!(
        items("aé😀".as_bytes(), b""),
        [&b"a"[..], "é".as_bytes(), "😀".as_bytes()]
    );
    assert_eq!(
        items(b"\xFFa\xC3\xE2\x82", b""),
        [&b"\xFF"[..], b"a", b"\xC3", b"\xE2", b"\x82"]
    );
    assert!(items(b"", b"").is_empty());
    // Overlong and surrogate encodings are not characters.
    assert_eq!(char_len(b"\xC0\x80"), 1);
    assert_eq!(char_len(b"\xED\xA0\x80"), 1);
    assert_eq!(char_len(b"\xF4\x90\x80\x80"), 1);
    assert_eq!(char_len("€".as_bytes()), 3);
    assert_eq!(char_len(b""), 0);
}

// ---- filter ----

#[test]
fn filter_keeps_matching_items() {
    let input = b"GET /a\nPOST /b\nGET /c";
    assert_eq!(
        bytes("filter", json!({"pattern": "^GET"}), input),
        b"GET /a\nGET /c"
    );
    assert_eq!(
        bytes("filter", json!({"pattern": "^GET", "invert": true}), input),
        b"POST /b"
    );
    // Each item is matched on its own: `$` is the item's end.
    assert_eq!(
        bytes(
            "filter",
            json!({"pattern": "a$", "delimiter": ","}),
            b"a,ab,ba"
        ),
        b"a,ba"
    );
    assert_eq!(
        bytes(
            "filter",
            json!({"pattern": "(?i)x", "delimiter": "\\r\\n"}),
            b"X\r\ny\r\nx"
        ),
        b"X\r\nx"
    );
    // A simple string is literal.
    assert_eq!(
        bytes("filter", json!({"pattern": {"simple": "a.b"}}), b"a.b\naxb"),
        b"a.b"
    );
    // An empty pattern matches every item (CyberChef's empty regex).
    assert_eq!(bytes("filter", json!({}), b"a\n\nb"), b"a\n\nb");
    assert_eq!(bytes("filter", json!({"invert": true}), b"a\n\nb"), b"");
    // An empty delimiter filters characters.
    assert_eq!(
        bytes(
            "filter",
            json!({"pattern": "[lé]", "delimiter": ""}),
            "héllo".as_bytes()
        ),
        "éll".as_bytes()
    );
}

#[test]
fn filter_is_byte_exact_on_non_utf8_input() {
    let input = b"a\xFF\nb\xFE\n\xFDa";
    assert_eq!(
        bytes("filter", json!({"pattern": "a"}), input),
        b"a\xFF\n\xFDa"
    );
    assert_eq!(
        bytes("filter", json!({"pattern": r"(?-u:\xFE)"}), input),
        b"b\xFE"
    );
    assert_eq!(
        bytes(
            "filter",
            json!({"pattern": {"simple": "b"}, "invert": true}),
            input
        ),
        b"a\xFF\n\xFDa"
    );
    // A delimiter that is not text.
    assert_eq!(
        bytes(
            "filter",
            json!({"pattern": "b", "delimiter": {"hex": "ff00"}}),
            b"ab\xFF\x00c\xFF\x00b\xFF"
        ),
        b"ab\xFF\x00b\xFF"
    );
}

#[test]
fn regex_arguments_refuse_look_around_and_back_references_with_a_position() {
    // The dialect is linear time: these two are what it leaves out.
    for (id, key) in [("filter", "pattern"), ("count-occurrences", "search")] {
        let e = build_err(id, json!({ key: "a(?=b)" }));
        assert_eq!(e.key(), Some(key), "{id}");
        assert_eq!(
            e.to_string(),
            format!(
                "{key}: regex: look-around, including look-ahead and look-behind, is not supported at 1"
            ),
            "{id}"
        );
        let e = build_err(id, json!({ key: r"(a)\1" }));
        assert_eq!(
            e.to_string(),
            format!("{key}: regex: backreferences are not supported at 3"),
            "{id}"
        );
        let e = build_err(id, json!({ key: "abc(def" }));
        assert_eq!(
            e.to_string(),
            format!("{key}: regex: unclosed group at 3"),
            "{id}"
        );
        // Over the pattern cap, and too large once compiled.
        let e = build_err(id, json!({ key: "a".repeat(MAX_PATTERN + 1) }));
        assert_eq!(e.to_string(), format!("{key}: over 4 KiB"), "{id}");
        let e = build_err(id, json!({ key: r"\w{1000}{1000}" }));
        assert_eq!(
            e.to_string(),
            format!("{key}: regex: pattern is too large once compiled"),
            "{id}"
        );
        // At the cap it builds, as a regex and as a string.
        op(id, json!({ key: "a".repeat(MAX_PATTERN) }));
        op(id, json!({ key: {"simple": "(".repeat(MAX_PATTERN)} }));
    }
}

#[test]
fn regex_scans_are_charged_by_pattern_size() {
    let n = 1 << 20;
    let linear = Cost::linear(n).work;
    for (id, key) in [("filter", "pattern"), ("count-occurrences", "search")] {
        assert_eq!(op(id, json!({ key: "a" })).cost(n).work, linear, "{id}");
        // 600 bytes of pattern: three times the scan (as the executor's
        // own regex steps are charged).
        let big = op(id, json!({ key: "a".repeat(600) }));
        assert_eq!(big.cost(n).work, 3 * linear, "{id}");
        assert_eq!(big.cost(n).memory, 0, "{id}");
        // A literal is one linear scan whatever its length.
        let literal = op(id, json!({ key: {"simple": "a".repeat(600)} }));
        assert_eq!(literal.cost(n).work, linear, "{id}");
    }
}

#[test]
fn filter_caps_and_cancellation() {
    let f = op("filter", json!({"pattern": "a"}));
    assert_eq!(f.apply_within(b"a\nb\na", 3).unwrap(), b"a\na");
    assert_eq!(
        f.apply_within(b"a\nb\na", 2),
        Err(OpError::OutputTooLarge { limit: 2 })
    );
    let big = b"a\n".repeat(64 * 1024);
    assert_eq!(cancelled(|cx| f.run(&big, cx)), Err(OpError::Cancelled));
}

// ---- sort ----

fn sorted(args: Value, input: &str) -> String {
    String::from_utf8(bytes("sort", args, input.as_bytes())).expect("text")
}

#[test]
fn sort_alphabetical_orders() {
    // By bytes: upper case before lower case.
    assert_eq!(sorted(json!({}), "b\na\nB\nA"), "A\nB\na\nb");
    // Ignoring case: equal items keep their input order.
    assert_eq!(
        sorted(
            json!({"order": "alphabetical_case_insensitive"}),
            "b\nA\na\nB"
        ),
        "A\na\nb\nB"
    );
    assert_eq!(
        sorted(
            json!({"order": "alphabetical_case_insensitive"}),
            "É\nz\né\nE"
        ),
        "E\nz\nÉ\né"
    );
    assert_eq!(sorted(json!({"delimiter": ","}), "c,a,b"), "a,b,c");
    assert_eq!(sorted(json!({"delimiter": ""}), "hello"), "ehllo");
    assert_eq!(sorted(json!({}), ""), "");
}

#[test]
fn sort_reverse_turns_the_sorted_list_around() {
    assert_eq!(sorted(json!({"reverse": true}), "b\na\nc"), "c\nb\na");
    // Ties come out in reverse input order (CyberChef reverses the sorted
    // array too).
    assert_eq!(
        sorted(
            json!({"order": "alphabetical_case_insensitive", "reverse": true}),
            "b\nA\na\nB"
        ),
        "B\nb\na\nA"
    );
}

#[test]
fn sort_ip_addresses() {
    assert_eq!(
        sorted(
            json!({"order": "ip_address"}),
            "10.0.0.2\n9.255.255.255\nfoo\n10.0.0.10\nbar\n192.168.1.1"
        ),
        "9.255.255.255\n10.0.0.2\n10.0.0.10\n192.168.1.1\nbar\nfoo"
    );
    // Not addresses: an octet over 255, three or five parts, a sign, hex.
    // They follow the addresses, by bytes.
    assert_eq!(
        sorted(
            json!({"order": "ip_address", "delimiter": ","}),
            "1.2.3.256,1.2.3,1.2.3.4.5,+1.2.3.4,0x1.2.3.4,1.2.3.4"
        ),
        "1.2.3.4,+1.2.3.4,0x1.2.3.4,1.2.3,1.2.3.256,1.2.3.4.5"
    );
    // Whitespace around an address is ignored (a CR left by a CRLF file);
    // equal addresses keep their input order.
    assert_eq!(
        sorted(
            json!({"order": "ip_address"}),
            "10.0.0.1\r\n010.0.0.1\n9.0.0.1\r"
        ),
        "9.0.0.1\r\n10.0.0.1\r\n010.0.0.1"
    );
}

#[test]
fn sort_numeric_is_natural_order() {
    assert_eq!(
        sorted(json!({"order": "numeric"}), "10\n9\n2\n1"),
        "1\n2\n9\n10"
    );
    assert_eq!(
        sorted(json!({"order": "numeric"}), "v1.10\nv1.9\nv1.2\nv10.0\nv2"),
        "v1.2\nv1.9\nv1.10\nv2\nv10.0"
    );
    // Any number of digits; leading zeros do not count; equal values are
    // ordered by bytes (the documented tie-break).
    assert_eq!(
        sorted(
            json!({"order": "numeric"}),
            "100000000000000000000000000000\n99999999999999999999999999999\n7\n07\n007"
        ),
        "007\n07\n7\n99999999999999999999999999999\n100000000000000000000000000000"
    );
    // A shorter item goes before a longer one that starts the same.
    assert_eq!(
        sorted(json!({"order": "numeric"}), "a1b\na1\na"),
        "a\na1\na1b"
    );
}

#[test]
fn sort_numeric_differs_from_cyberchef_for_items_that_start_with_text() {
    // CyberChef reads an item that starts with a letter as starting with an
    // empty number equal to 0, so it gives "abc\n12" here, but "0\nabc" for
    // "abc\n0": not one order. HEXE puts a number before a non-number at
    // the same position, always.
    assert_eq!(sorted(json!({"order": "numeric"}), "abc\n12"), "12\nabc");
    assert_eq!(sorted(json!({"order": "numeric"}), "abc\n0"), "0\nabc");
}

#[test]
fn sort_hexadecimal_and_length() {
    assert_eq!(
        sorted(
            json!({"order": "numeric_hexadecimal", "delimiter": " "}),
            "ff 1F A 9 0a 100"
        ),
        "9 0a A 1F ff 100"
    );
    // Length is in characters: `é` is one.
    assert_eq!(
        sorted(json!({"order": "length"}), "ccc\na\nbb\né\n"),
        "\na\né\nbb\nccc"
    );
}

#[test]
fn sort_is_byte_exact_on_non_utf8_input() {
    assert_eq!(bytes("sort", json!({}), b"\xFF\n\x80\na"), b"a\n\x80\n\xFF");
    // Ignoring case, a byte that is not UTF-8 sorts after every character.
    let input = [&b"\xFF\n"[..], "\u{10FFFF}".as_bytes(), b"\nz\nA"].concat();
    assert_eq!(
        bytes(
            "sort",
            json!({"order": "alphabetical_case_insensitive"}),
            &input
        ),
        [&b"A\nz\n"[..], "\u{10FFFF}".as_bytes(), b"\n\xFF"].concat()
    );
    // Length counts a stray byte as one character.
    assert_eq!(
        bytes(
            "sort",
            json!({"order": "length"}),
            b"\xFF\xFE\n\xC3\xA9\nab\n\x80"
        ),
        b"\xC3\xA9\n\x80\n\xFF\xFE\nab"
    );
}

#[test]
fn sort_merges_long_inputs_like_a_stable_sort() {
    // More than one run of the merge sort: 5,000 items from a fixed
    // generator, many of them equal ignoring case and leading zeros.
    let mut state = 12345u32;
    let lines: Vec<String> = (0..5000)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let n = (state >> 16) % 300;
            if i % 3 == 0 {
                format!("0{n}x")
            } else {
                format!("{n}X")
            }
        })
        .collect();
    let input = lines.join("\n");
    for order in ["alphabetical_case_insensitive", "numeric", "length"] {
        let got = sorted(json!({"order": order}), &input);
        let mut want: Vec<&str> = lines.iter().map(String::as_str).collect();
        match order {
            "numeric" => want.sort_by(|a, b| {
                let num = |s: &str| {
                    s.trim_end_matches(['x', 'X'])
                        .parse::<u32>()
                        .expect("number")
                };
                // The number, then the text after it, then the bytes.
                num(a)
                    .cmp(&num(b))
                    .then_with(|| a[a.len() - 1..].cmp(&b[b.len() - 1..]))
                    .then_with(|| a.cmp(b))
            }),
            "length" => want.sort_by_key(|s| s.len()),
            _ => want.sort_by_key(|s| s.to_lowercase()),
        }
        assert_eq!(got, want.join("\n"), "{order}");
        // The same bytes every time.
        assert_eq!(got, sorted(json!({"order": order}), &input), "{order}");
    }
}

#[test]
fn sort_item_cap_memory_and_cancellation() {
    let mut s = super::sort::build_sort(&json!({"delimiter": ","})).expect("builds");
    s.max_items = 3;
    assert_eq!(s.apply(b"c,a,b").unwrap(), b"a,b,c");
    assert_eq!(
        s.apply(b"c,a,b,d"),
        Err(OpError::Refused("more than 3 items to sort".to_owned()))
    );
    // The real cap is in the declared memory: two lists of slices.
    let s = op("sort", json!({}));
    assert_eq!(s.cost(0).memory, 32);
    assert_eq!(s.cost(1 << 20).memory, 32 * ((1 << 20) + 1));
    assert_eq!(s.cost(64 << 20).memory, 32 * 4_000_000);
    assert_eq!(
        op("sort", json!({"delimiter": "\\r\\n"}))
            .cost(1 << 20)
            .memory,
        32 * ((1 << 19) + 1)
    );
    // n log n work.
    assert_eq!(s.cost(1 << 20).work, Cost::linear(1 << 20).work * 21);
    assert!(s.cost(64 << 20).work < Profile::Workbench.budgets().work);
    // The output is as long as the input.
    assert_eq!(s.apply_within(b"b\na", 3).unwrap(), b"a\nb");
    assert_eq!(
        s.apply_within(b"b\na", 2),
        Err(OpError::OutputTooLarge { limit: 2 })
    );
    let big = b"b\na\n".repeat(40_000);
    assert_eq!(cancelled(|cx| s.run(&big, cx)), Err(OpError::Cancelled));
}

#[test]
fn a_payload_recipe_refuses_a_sort_that_could_hold_too_much() {
    let run = |len: usize| {
        let mut recipe = Recipe::new("t");
        recipe.operations.push(RecipeOp::new("sort"));
        recipe
            .build(OpRegistry::builtin(), Profile::Payload)
            .expect("builds: the argument-only cost is small")
            .run(&b"b\na\n".repeat(len / 4), &RunLimits::default())
    };
    // 8 MiB of memory is 262,144 items: an input that could hold more is
    // refused before the sort starts.
    assert_eq!(run(200 * 1024).status, RunStatus::Ran);
    assert!(matches!(
        run(600 * 1024).status,
        RunStatus::Failed {
            position: 1,
            error: OpError::Cost { what: "memory", .. },
            ..
        }
    ));
}

// ---- unique ----

#[test]
fn unique_keeps_first_occurrences_in_input_order() {
    assert_eq!(bytes("unique", json!({}), b"a\nb\na\nc\nb"), b"a\nb\nc");
    assert_eq!(
        bytes(
            "unique",
            json!({"display_count": true}),
            b"a\nb\na\nc\nb\na"
        ),
        b"3 a\n2 b\n1 c"
    );
    assert_eq!(
        bytes("unique", json!({"delimiter": ", "}), b"x, y, x, X"),
        b"x, y, X"
    );
    assert_eq!(
        bytes("unique", json!({"delimiter": ""}), "héllo é".as_bytes()),
        "hélo ".as_bytes()
    );
    assert_eq!(bytes("unique", json!({}), b""), b"");
    assert_eq!(bytes("unique", json!({"display_count": true}), b""), b"1 ");
    // Bytes, not text: nothing is decoded or normalised.
    assert_eq!(
        bytes("unique", json!({}), b"\xFF\n\xFF\n\xFE\na\r\na"),
        b"\xFF\n\xFE\na\r\na"
    );
}

#[test]
fn unique_count_differs_from_cyberchef_for_number_like_items() {
    // CyberChef counts in a JavaScript object, whose integer-like keys come
    // out first and in numeric order: it gives "1 1\n1 2\n1 b" here. HEXE
    // keeps the input order for every item.
    assert_eq!(
        bytes("unique", json!({"display_count": true}), b"2\n1\nb"),
        b"1 2\n1 1\n1 b"
    );
}

#[test]
fn unique_cap_memory_and_cancellation() {
    let mut u = super::unique::build_unique(&json!({"delimiter": ","})).expect("builds");
    u.max_distinct = 2;
    assert_eq!(u.apply(b"a,b,a,b,a").unwrap(), b"a,b");
    assert_eq!(
        u.apply(b"a,b,a,c"),
        Err(OpError::Refused("more than 2 distinct items".to_owned()))
    );
    let u = op("unique", json!({"display_count": true}));
    assert_eq!(u.cost(1 << 16).memory, 96 * ((1 << 16) + 1));
    assert_eq!(u.cost(64 << 20).memory, 96 * 1_000_000);
    assert!(u.cost(64 << 20).memory <= Profile::Workbench.budgets().memory);
    // The counts make the output longer than the input.
    assert_eq!(u.apply_within(b"a\nb", 7).unwrap(), b"1 a\n1 b");
    assert_eq!(
        u.apply_within(b"a\nb", 6),
        Err(OpError::OutputTooLarge { limit: 6 })
    );
    let big = b"a\n".repeat(64 * 1024);
    assert_eq!(cancelled(|cx| u.run(&big, cx)), Err(OpError::Cancelled));
}

// ---- reverse ----

#[test]
fn reverse_by_byte_character_and_line() {
    assert_eq!(bytes("reverse", json!({"by": "byte"}), b"abc"), b"cba");
    // The default is by character, as CyberChef's.
    assert_eq!(
        bytes("reverse", json!({}), "añb😀".as_bytes()),
        "😀bña".as_bytes()
    );
    assert_eq!(
        bytes("reverse", json!({"by": "byte"}), "é".as_bytes()),
        b"\xA9\xC3"
    );
    assert_eq!(
        bytes("reverse", json!({"by": "line"}), b"a\nb\nc"),
        b"c\nb\na"
    );
    // A trailing line feed ends an empty last line, which comes first
    // (CyberChef: the same bytes).
    assert_eq!(
        bytes("reverse", json!({"by": "line"}), b"a\nb\n"),
        b"\nb\na"
    );
    assert_eq!(
        bytes("reverse", json!({"by": "line"}), b"a\r\nb"),
        b"b\na\r"
    );
    for by in ["byte", "character", "line"] {
        assert_eq!(bytes("reverse", json!({"by": by}), b""), b"", "{by}");
    }
}

#[test]
fn reverse_by_character_keeps_stray_bytes() {
    // CyberChef decodes the input first; HEXE never does, so a byte that is
    // not UTF-8 is a character of its own and comes back unchanged.
    assert_eq!(
        bytes("reverse", json!({}), b"a\xFF\xC3\xA9\xC3"),
        b"\xC3\xC3\xA9\xFFa"
    );
    let r = op("reverse", json!({}));
    assert_eq!(r.apply_within(b"abc", 3).unwrap(), b"cba");
    assert_eq!(
        r.apply_within(b"abc", 2),
        Err(OpError::OutputTooLarge { limit: 2 })
    );
    let big = vec![b'a'; 200_000];
    for by in ["byte", "character", "line"] {
        let r = op("reverse", json!({"by": by}));
        assert_eq!(
            cancelled(|cx| r.run(&big, cx)),
            Err(OpError::Cancelled),
            "{by}"
        );
    }
}

// ---- split ----

#[test]
fn split_replaces_one_delimiter_with_another() {
    // The defaults are CyberChef's: a comma becomes a line feed.
    assert_eq!(bytes("split", json!({}), b"a,b,,c"), b"a\nb\n\nc");
    assert_eq!(
        bytes(
            "split",
            json!({"split": "\\r\\n", "join": ", "}),
            b"a\r\nb\r\nc"
        ),
        b"a, b, c"
    );
    assert_eq!(
        bytes("split", json!({"split": "", "join": "-"}), "héy".as_bytes()),
        "h-é-y".as_bytes()
    );
    assert_eq!(bytes("split", json!({"join": ""}), b"a,b,c"), b"abc");
    assert_eq!(
        bytes(
            "split",
            json!({"split": {"hex": "00"}, "join": {"hex": "ff fe"}}),
            b"a\x00\xC3\x00b"
        ),
        b"a\xFF\xFE\xC3\xFF\xFEb"
    );
    assert_eq!(bytes("split", json!({}), b""), b"");
    assert_eq!(
        build_err("split", json!({"split": "a".repeat(65)})).to_string(),
        "split: over 64 bytes"
    );
    assert_eq!(
        build_err("split", json!({"join": "\\q"})).to_string(),
        "join: escaped: unknown escape at 0"
    );
}

#[test]
fn split_stops_at_the_cap() {
    let s = op("split", json!({"join": "<->"}));
    assert_eq!(s.apply_within(b"a,b,c", 9).unwrap(), b"a<->b<->c");
    assert_eq!(
        s.apply_within(b"a,b,c", 8),
        Err(OpError::OutputTooLarge { limit: 8 })
    );
    let big = b"a,".repeat(64 * 1024);
    assert_eq!(cancelled(|cx| s.run(&big, cx)), Err(OpError::Cancelled));
}

// ---- remove-whitespace, remove-null-bytes ----

#[test]
fn remove_whitespace_removes_the_chosen_bytes() {
    let input = b"a b\tc\r\nd\x0Ce.f";
    assert_eq!(bytes("remove-whitespace", json!({}), input), b"abcde.f");
    assert_eq!(
        bytes("remove-whitespace", json!({"full_stops": true}), input),
        b"abcdef"
    );
    // Carriage returns and line feeds only (the arguments CyberChef's QR
    // code tests use).
    assert_eq!(
        bytes(
            "remove-whitespace",
            json!({"spaces": false, "tabs": false, "form_feeds": false}),
            input
        ),
        b"a b\tcd\x0Ce.f"
    );
    let none = || {
        json!({"spaces": false, "carriage_returns": false, "line_feeds": false,
            "tabs": false, "form_feeds": false})
    };
    assert_eq!(bytes("remove-whitespace", none(), input), input);
    for (key, kept) in [
        ("spaces", &b"ab\tc\r\nd\x0Ce.f"[..]),
        ("carriage_returns", b"a b\tc\nd\x0Ce.f"),
        ("line_feeds", b"a b\tc\rd\x0Ce.f"),
        ("tabs", b"a bc\r\nd\x0Ce.f"),
        ("form_feeds", b"a b\tc\r\nde.f"),
        ("full_stops", b"a b\tc\r\nd\x0Cef"),
    ] {
        let mut args = none();
        args[key] = json!(true);
        assert_eq!(bytes("remove-whitespace", args, input), kept, "{key}");
    }
    // ASCII bytes only: a no-break space, a vertical tab and bytes that are
    // not UTF-8 stay.
    assert_eq!(
        bytes(
            "remove-whitespace",
            json!({}),
            b" \xC2\xA0 \x0B \xFF\x20\xFE"
        ),
        b"\xC2\xA0\x0B\xFF\xFE"
    );
}

#[test]
fn remove_null_bytes_known_answer() {
    // "hello" in UTF-16LE.
    assert_eq!(
        bytes("remove-null-bytes", json!({}), b"h\0e\0l\0l\0o\0"),
        b"hello"
    );
    assert_eq!(
        bytes("remove-null-bytes", json!({}), b"\0\0\xFF\0\x01 \0"),
        b"\xFF\x01 "
    );
    assert_eq!(bytes("remove-null-bytes", json!({}), b""), b"");
}

#[test]
fn the_removers_respect_cap_and_cancellation() {
    for id in ["remove-whitespace", "remove-null-bytes"] {
        let r = op(id, json!({}));
        assert_eq!(r.apply_within(b"a \0b", 3).unwrap().len(), 3, "{id}");
        assert_eq!(
            r.apply_within(b"a \0b", 2),
            Err(OpError::OutputTooLarge { limit: 2 }),
            "{id}"
        );
        assert_eq!(
            cancelled(|cx| r.run(b"a b", cx)),
            Err(OpError::Cancelled),
            "{id}"
        );
    }
}

// ---- count-occurrences ----

fn count(args: Value, input: &[u8]) -> String {
    String::from_utf8(bytes("count-occurrences", args, input)).expect("a number")
}

#[test]
fn count_occurrences_of_strings_and_patterns() {
    // A regular expression ignores case, as CyberChef's (flags "gi").
    assert_eq!(count(json!({"search": "talk"}), b"Talk the talk"), "2");
    assert_eq!(count(json!({"search": "(?-i)talk"}), b"Talk the talk"), "1");
    assert_eq!(count(json!({"search": r"\d+"}), b"a1b22c333"), "3");
    // Empty matches count, as in JavaScript's "abc".match(/x*/g).
    assert_eq!(count(json!({"search": "x*"}), b"abc"), "4");
    // Strings are exact, and literal.
    assert_eq!(
        count(json!({"search": {"simple": "talk"}}), b"Talk the talk"),
        "1"
    );
    assert_eq!(count(json!({"search": {"simple": "a.b"}}), b"a.b axb"), "1");
    assert_eq!(count(json!({"search": {"simple": "\\n"}}), b"a\nb\\n"), "1");
    assert_eq!(
        count(json!({"search": {"extended": "\\n"}}), b"a\nb\n\\n"),
        "2"
    );
    // Occurrences do not overlap.
    assert_eq!(count(json!({"search": {"simple": "aa"}}), b"aaaaa"), "2");
    // Nothing to look for, nothing to find: 0, as CyberChef.
    assert_eq!(count(json!({}), b"abc"), "0");
    assert_eq!(count(json!({"search": {"simple": ""}}), b"abc"), "0");
    assert_eq!(count(json!({"search": "z"}), b"abc"), "0");
    assert_eq!(count(json!({"search": "a"}), b""), "0");
}

#[test]
fn count_occurrences_in_bytes_that_are_not_utf8() {
    let input = b"\xFFa\xFF\xFEa\xFF";
    assert_eq!(count(json!({"search": {"extended": "\\xFF"}}), input), "3");
    assert_eq!(
        count(json!({"search": {"extended": "\\xff\\xfe"}}), input),
        "1"
    );
    assert_eq!(count(json!({"search": {"simple": "a"}}), input), "2");
    assert_eq!(count(json!({"search": r"(?-u:\xFF)"}), input), "3");
    // `.` is a character: it does not match a stray byte.
    assert_eq!(count(json!({"search": "."}), input), "2");
}

#[test]
fn count_occurrences_refuses_what_cyberchef_counts_as_zero() {
    // CyberChef swallows a pattern that does not compile and answers 0;
    // HEXE refuses to build the step and says where the pattern is wrong.
    assert_eq!(
        build_err("count-occurrences", json!({"search": "["})).to_string(),
        "search: regex: unclosed character class at 0"
    );
    // CyberChef leaves an unknown escape as it is; HEXE's byte arguments
    // are strict about escapes everywhere.
    let e = build_err("count-occurrences", json!({"search": {"extended": "\\q"}}));
    assert_eq!(e.to_string(), "search: escaped: unknown escape at 0");
    assert_eq!(e.key(), Some("search"));
    let c = op("count-occurrences", json!({"search": "a"}));
    assert_eq!(c.apply_within(b"aaaaaaaaaa", 2).unwrap(), b"10");
    assert_eq!(
        c.apply_within(b"aaaaaaaaaa", 1),
        Err(OpError::OutputTooLarge { limit: 1 })
    );
    let big = vec![b'a'; 200_000];
    assert_eq!(cancelled(|cx| c.run(&big, cx)), Err(OpError::Cancelled));
}

// ---- diff ----

fn diff(args: Value, input: &str) -> String {
    String::from_utf8(bytes("diff", args, input.as_bytes())).expect("text")
}

/// The first and the second sample read back from an inline diff (the
/// first is the text without what was added, the second without what was
/// removed), and the number of characters marked.
fn undo_inline(marked: &str) -> (String, String, usize) {
    let (mut first, mut second, mut changed) = (String::new(), String::new(), 0);
    let mut rest = marked;
    while let Some(c) = rest.chars().next() {
        let removed = rest.starts_with("[-");
        if !removed && !rest.starts_with("{+") {
            first.push(c);
            second.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let end = rest
            .find(if removed { "-]" } else { "+}" })
            .expect("a closing marker");
        let inner = &rest[2..end];
        changed += inner.chars().count();
        if removed {
            first.push_str(inner);
        } else {
            second.push_str(inner);
        }
        rest = &rest[end + 2..];
    }
    (first, second, changed)
}

#[test]
fn diff_finds_the_shortest_edit_script_of_myers_example() {
    // Myers, "An O(ND) Difference Algorithm and Its Variations" (1986),
    // figure 1 and section 2: A = ABCABBA, B = CBABAC, and the shortest
    // edit script has D = 5 edits (the longest common subsequence has 4).
    let out = diff(json!({}), "ABCABBA\n\nCBABAC");
    let (first, second, changed) = undo_inline(&out);
    assert_eq!(first, "ABCABBA");
    assert_eq!(second, "CBABAC");
    assert_eq!(changed, 5, "{out}");
    let only_changes = diff(json!({"show_subtraction": true}), "ABCABBA\n\nCBABAC");
    assert_eq!(undo_inline(&only_changes).2, 5);
    assert!(only_changes.chars().all(|c| "[-]{+}ABC".contains(c)));
}

#[test]
fn diff_inline_by_character_and_word() {
    assert_eq!(diff(json!({}), "testing23\n\ntesting123"), "testing{+1+}23");
    assert_eq!(diff(json!({}), "same\n\nsame"), "same");
    assert_eq!(diff(json!({}), "\n\n"), "");
    assert_eq!(diff(json!({}), "abc\n\n"), "[-abc-]");
    assert_eq!(diff(json!({}), "\n\nabc"), "{+abc+}");
    assert_eq!(diff(json!({}), "naïve\n\nnaive"), "na[-ï-]{+i+}ve");
    assert_eq!(
        diff(json!({"by": "word"}), "one two\n\none two three"),
        "one two{+ three+}"
    );
    assert_eq!(
        diff(json!({"by": "word"}), "the quick fox\n\nthe slow fox"),
        "the [-quick-]{+slow+} fox"
    );
    // Whitespace is compared too.
    assert_eq!(diff(json!({"by": "word"}), "a b\n\na  b"), "a[- -]{+  +}b");
    // What is shown.
    let args = |added: bool, removed: bool, subtraction: bool| {
        json!({"by": "word", "show_added": added, "show_removed": removed,
               "show_subtraction": subtraction})
    };
    let input = "the quick fox\n\nthe slow fox";
    assert_eq!(diff(args(true, false, false), input), "the {+slow+} fox");
    assert_eq!(diff(args(false, true, false), input), "the [-quick-] fox");
    assert_eq!(diff(args(false, false, false), input), "the  fox");
    assert_eq!(diff(args(true, true, true), input), "[-quick-]{+slow+}");
    assert_eq!(diff(args(false, false, true), input), "");
    // Another delimiter.
    assert_eq!(
        diff(json!({"sample_delimiter": "|"}), "abc|abd"),
        "ab[-c-]{+d+}"
    );
}

#[test]
fn diff_by_line_prefixes_every_line() {
    let input = "a\nb\nc\n\na\nx\nc\nd";
    assert_eq!(diff(json!({"by": "line"}), input), " a\n-b\n+x\n c\n+d");
    assert_eq!(
        diff(json!({"by": "line", "show_removed": false}), input),
        " a\n+x\n c\n+d"
    );
    assert_eq!(
        diff(json!({"by": "line", "show_subtraction": true}), input),
        "-b\n+x\n+d"
    );
    // A carriage return is part of its line; an empty line is a line.
    assert_eq!(
        diff(
            json!({"by": "line", "sample_delimiter": "==="}),
            "a\r\n\n===a\n\n"
        ),
        "-a\r\n+a\n \n "
    );
}

#[test]
fn diff_is_byte_exact_on_non_utf8_samples() {
    assert_eq!(
        bytes("diff", json!({}), b"a\xFFb\n\na\xFEb"),
        b"a[-\xFF-]{+\xFE+}b"
    );
    assert_eq!(
        bytes(
            "diff",
            json!({"by": "line", "sample_delimiter": {"hex": "00"}}),
            b"\xFF\nx\x00\xFF\ny"
        ),
        b" \xFF\n-x\n+y"
    );
}

#[test]
fn diff_needs_exactly_two_samples() {
    // CyberChef: "Incorrect number of samples".
    assert_eq!(
        run_err("diff", json!({}), b"only one").to_string(),
        "one sample only: the sample delimiter does not occur in the input"
    );
    let e = run_err("diff", json!({}), b"a\n\nb\n\nc");
    assert_eq!(
        e,
        OpError::Invalid {
            offset: 4,
            message: "more than two samples: the sample delimiter occurs again".to_owned()
        }
    );
    assert_eq!(
        e.to_string(),
        "more than two samples: the sample delimiter occurs again at byte 4"
    );
    let e = build_err("diff", json!({"sample_delimiter": ""}));
    assert_eq!(e.to_string(), "sample_delimiter: the delimiter is empty");
    assert_eq!(e.key(), Some("sample_delimiter"));
}

#[test]
fn diff_fails_rather_than_write_a_coarse_diff() {
    // Two samples with nothing in common: the search needs about n^2 work.
    let a: String = (0..400u32)
        .map(|i| char::from_u32(u32::from(b'a') + i % 13).expect("a letter"))
        .collect();
    let b: String = (0..400u32)
        .map(|i| char::from_u32(u32::from(b'A') + i % 11).expect("a letter"))
        .collect();
    let input = format!("{a}\n\n{b}");
    let mut d = super::diff::build_diff(&json!({})).expect("builds");
    assert!(
        d.apply(input.as_bytes()).is_ok(),
        "within the Comparer's budget"
    );
    d.max_work = 1000;
    assert_eq!(
        d.apply(input.as_bytes()),
        Err(OpError::Refused(
            "the samples differ too much to compare within the work budget (try by word or by line, or smaller samples)"
                .to_owned()
        ))
    );
    // A small difference still fits the small budget.
    assert_eq!(
        d.apply(format!("{a}\n\n{a}!").as_bytes()).unwrap(),
        format!("{a}{{+!+}}").as_bytes()
    );
}

#[test]
fn diff_limits_cost_and_cancellation() {
    // One token more than the Comparer's cap.
    let mut input = vec![b'a'; 1_000_001];
    input.extend_from_slice(b"\n\na");
    assert_eq!(
        run_err("diff", json!({}), &input),
        OpError::Refused("a sample has more than 1000000 characters to compare".to_owned())
    );
    assert_eq!(
        run_err(
            "diff",
            json!({"by": "line", "sample_delimiter": "|"}),
            &[b"\n".repeat(1_000_000), b"|x".to_vec()].concat()
        ),
        OpError::Refused("a sample has more than 1000000 lines to compare".to_owned())
    );
    // By word the whitespace between two words is a token too: 500,001
    // words and as many spaces are over the cap, 500,000 words with the
    // 500,000 spaces are at it.
    let words = |n: usize| [b"a ".repeat(n), b"|a".to_vec()].concat();
    assert_eq!(
        run_err(
            "diff",
            json!({"by": "word", "sample_delimiter": "|"}),
            &words(500_001)
        ),
        OpError::Refused("a sample has more than 1000000 words and spaces to compare".to_owned())
    );
    assert_eq!(
        bytes(
            "diff",
            json!({"by": "word", "sample_delimiter": "|", "show_subtraction": true,
                "show_removed": false}),
            &words(500_000)
        ),
        b""
    );
    // At the cap it runs: a million equal lines on both sides.
    let lines = [b"\n".repeat(999_999), b"|".to_vec(), b"\n".repeat(999_999)].concat();
    assert_eq!(
        bytes(
            "diff",
            json!({"by": "line", "sample_delimiter": "|", "show_subtraction": true}),
            &lines
        ),
        b""
    );
    let d = op("diff", json!({}));
    // The declared work is linear plus the search, which is n^2 for small
    // inputs and never more than the Comparer's budget.
    assert_eq!(d.cost(0).work, 4);
    assert_eq!(d.cost(640).work, 4 * 11 + 640 * 640 / 64);
    assert_eq!(d.cost(64 << 20).work, 4 * ((1 << 20) + 1) + 20_000_000 / 64);
    assert_eq!(d.cost(1000).memory, 1000 * 72 + 2014 * 8);
    assert!(d.cost(64 << 20).memory <= Profile::Workbench.budgets().memory);
    assert_eq!(d.apply_within(b"ab\n\nac", 11).unwrap(), b"a[-b-]{+c+}");
    assert_eq!(
        d.apply_within(b"ab\n\nac", 10),
        Err(OpError::OutputTooLarge { limit: 10 })
    );
    assert_eq!(
        cancelled(|cx| d.run(b"ab\n\nac", cx)),
        Err(OpError::Cancelled)
    );
}

// ---- properties: arbitrary bytes, arbitrary valid arguments ----

fn any_input() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..120),
        "[ab,\\n\\r .0-9éß😀]{0,60}".prop_map(String::into_bytes),
        prop::collection::vec(prop::sample::select(&b"a\n,\xFF\xC3\xA9 "[..]), 0..80),
    ]
}

/// A delimiter argument in one of its written forms.
fn any_delimiter() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(json!("\\n")),
        Just(json!(",")),
        Just(json!("")),
        Just(json!("\\r\\n")),
        Just(json!({"utf8": "é"})),
        prop::collection::vec(any::<u8>(), 0..4).prop_map(|b| {
            json!({"hex": b.iter().map(|x| format!("{x:02x}")).collect::<String>()})
        }),
    ]
}

/// The bytes a delimiter argument of [`any_delimiter`] stands for.
fn delimiter_bytes(written: &Value) -> Vec<u8> {
    let (format, text) = match written {
        Value::String(text) => (ByteFormat::Escaped, text.as_str()),
        other => {
            let (name, text) = other
                .as_object()
                .and_then(|table| table.iter().next())
                .expect("a one-key table");
            (
                ByteFormat::from_name(name).expect("a format"),
                text.as_str().expect("text"),
            )
        }
    };
    format.decode(text).expect("a valid delimiter")
}

/// A search argument: patterns that build, and text that may not.
fn any_search(options: &'static [&'static str]) -> impl Strategy<Value = Value> {
    prop_oneof![
        prop::sample::select(vec![
            "",
            "a",
            "^a",
            "a$",
            "[0-9]+",
            "(?i)A|b",
            ".",
            r"(?-u:\xFF)",
            r"\s*"
        ])
        .prop_map(|p| json!(p)),
        ("[ -~]{0,6}", prop::sample::select(options))
            .prop_map(|(text, option)| json!({ option: text })),
    ]
}

/// Builds `id` (a refusal must name an argument) and applies it with and
/// without a tight cap; gives the uncapped result.
fn exercise(
    id: &str,
    args: &Value,
    input: &[u8],
    limit: usize,
) -> Result<Option<Vec<u8>>, TestCaseError> {
    let built = match (lookup(id).expect("registered").build)(args) {
        Ok(built) => built,
        Err(e) => {
            prop_assert!(e.key().is_some(), "{id}: {e}");
            return Ok(None);
        }
    };
    let full = built.apply(input);
    match built.apply_within(input, limit) {
        Ok(out) => {
            prop_assert!(out.len() <= limit, "{id}: over the cap");
            prop_assert_eq!(
                Some(&out),
                full.as_ref().ok(),
                "{}: the cap changed the bytes",
                id
            );
        }
        Err(OpError::OutputTooLarge { limit: l }) => {
            prop_assert_eq!(l, limit);
            if let Ok(out) = &full {
                prop_assert!(out.len() > limit, "{id}: refused under the cap");
            }
        }
        Err(e) => prop_assert_eq!(Some(e), full.clone().err(), "{}", id),
    }
    prop_assert!(
        built.cost(input.len()).work >= built.cost(0).work,
        "{id}: the cost shrinks"
    );
    Ok(full.ok())
}

proptest! {
    #[test]
    fn filter_never_panics_and_keeps_only_matches(
        input in any_input(),
        delimiter in any_delimiter(),
        search in any_search(&["regex", "simple"]),
        invert: bool,
        limit in 0usize..200,
    ) {
        let args = json!({"delimiter": delimiter, "pattern": search, "invert": invert});
        exercise("filter", &args, &input, limit)?;
        // A simple string: every kept item holds it (or, inverted, none).
        let out = bytes(
            "filter",
            json!({"delimiter": ",", "pattern": {"simple": "a"}, "invert": invert}),
            &input,
        );
        let want: Vec<&[u8]> = items(&input, b",")
            .into_iter()
            .filter(|i| i.contains(&b'a') != invert)
            .collect();
        prop_assert_eq!(out, want.join(&b","[..]));
        // An empty pattern keeps everything.
        prop_assert_eq!(bytes("filter", json!({"delimiter": delimiter}), &input), input);
    }

    #[test]
    fn sort_never_panics_and_permutes_its_items(
        input in any_input(),
        delimiter in any_delimiter(),
        order in prop::sample::select(vec![
            "alphabetical_case_sensitive", "alphabetical_case_insensitive", "ip_address",
            "numeric", "numeric_hexadecimal", "length",
        ]),
        reverse: bool,
        limit in 0usize..200,
    ) {
        let args = json!({"delimiter": delimiter, "order": order, "reverse": reverse});
        let out = exercise("sort", &args, &input, limit)?.expect("sort takes any bytes");
        prop_assert_eq!(out.len(), input.len());
        let mut before = input.clone();
        let mut after = out.clone();
        before.sort_unstable();
        after.sort_unstable();
        prop_assert_eq!(before, after, "the same bytes");
        // Sorting a sorted input changes nothing (stable, and a total order).
        if !reverse {
            prop_assert_eq!(bytes("sort", args, &out), out);
        }
    }

    #[test]
    fn unique_never_panics_and_is_idempotent(
        input in any_input(),
        delimiter in any_delimiter(),
        display_count: bool,
        limit in 0usize..200,
    ) {
        let args = json!({"delimiter": delimiter, "display_count": display_count});
        exercise("unique", &args, &input, limit)?.expect("unique takes any bytes");
        let once = bytes("unique", json!({"delimiter": ","}), &input);
        let kept = items(&once, b",");
        let all = items(&input, b",");
        for (i, item) in kept.iter().enumerate() {
            prop_assert!(!kept[..i].contains(item), "an item twice");
            prop_assert!(all.contains(item));
        }
        prop_assert_eq!(bytes("unique", json!({"delimiter": ","}), &once), once);
    }

    #[test]
    fn reverse_never_panics_and_undoes_itself(
        input in any_input(),
        text in "[ab\\n éß😀]{0,40}",
        by in prop::sample::select(vec!["byte", "character", "line"]),
        limit in 0usize..200,
    ) {
        let args = json!({"by": by});
        let out = exercise("reverse", &args, &input, limit)?.expect("reverse takes any bytes");
        prop_assert_eq!(out.len(), input.len());
        let mut before = input.clone();
        let mut after = out.clone();
        before.sort_unstable();
        after.sort_unstable();
        prop_assert_eq!(before, after, "the same bytes");
        // Bytes and lines turn back for any input. Characters do for text:
        // stray bytes can come to form a character once they are reversed
        // (A9 C3 becomes C3 A9, an e acute), which then stays together.
        if by != "character" {
            prop_assert_eq!(bytes("reverse", args.clone(), &out), input);
        }
        let turned = bytes("reverse", args.clone(), text.as_bytes());
        prop_assert_eq!(bytes("reverse", args, &turned), text.as_bytes());
        if by == "character" {
            prop_assert_eq!(turned, text.chars().rev().collect::<String>().into_bytes());
        }
    }

    #[test]
    fn split_never_panics_and_joins_back(
        input in any_input(),
        split in any_delimiter(),
        join in any_delimiter(),
        limit in 0usize..200,
    ) {
        let args = json!({"split": split, "join": join});
        exercise("split", &args, &input, limit)?.expect("split takes any bytes");
        // Joining with what was split on gives the input back.
        prop_assert_eq!(bytes("split", json!({"split": split, "join": split}), &input), input);
    }

    #[test]
    fn the_removers_never_panic_and_remove_exactly_their_bytes(
        input in any_input(),
        flags in prop::collection::vec(any::<bool>(), 6),
        limit in 0usize..200,
    ) {
        let keys = ["spaces", "carriage_returns", "line_feeds", "tabs", "form_feeds", "full_stops"];
        let removed: Vec<u8> = b" \r\n\t\x0C."
            .iter()
            .zip(&flags)
            .filter(|(_, on)| **on)
            .map(|(b, _)| *b)
            .collect();
        let args = Value::Object(
            keys.iter().zip(&flags).map(|(k, on)| ((*k).to_owned(), json!(on))).collect(),
        );
        let out = exercise("remove-whitespace", &args, &input, limit)?.expect("takes any bytes");
        let want: Vec<u8> = input.iter().copied().filter(|b| !removed.contains(b)).collect();
        prop_assert_eq!(out, want);
        let out = exercise("remove-null-bytes", &json!({}), &input, limit)?.expect("takes any bytes");
        let want: Vec<u8> = input.iter().copied().filter(|b| *b != 0).collect();
        prop_assert_eq!(out, want);
    }

    #[test]
    fn count_occurrences_never_panics_and_counts_like_a_split(
        input in any_input(),
        search in any_search(&["regex", "extended", "simple"]),
        needle in prop::collection::vec(prop::sample::select(&b"a\n,\xFF "[..]), 1..3),
        limit in 0usize..4,
    ) {
        exercise("count-occurrences", &json!({"search": search}), &input, limit)?;
        // CyberChef's count is split(needle).length - 1.
        let hex: String = needle.iter().map(|b| format!("\\x{b:02x}")).collect();
        let got = bytes("count-occurrences", json!({"search": {"extended": hex}}), &input);
        prop_assert_eq!(got, (items(&input, &needle).len() - 1).to_string().into_bytes());
    }

    #[test]
    fn diff_never_panics_and_both_samples_can_be_read_back(
        a in "[abc \\n]{0,40}",
        b in "[abc \\n]{0,40}",
        raw in any_input(),
        by in prop::sample::select(vec!["character", "word", "line"]),
        flags in prop::collection::vec(any::<bool>(), 3),
        limit in 0usize..200,
    ) {
        let args = json!({"by": by, "show_added": flags[0], "show_removed": flags[1],
            "show_subtraction": flags[2]});
        // Any bytes: an error or a result, never a panic.
        exercise("diff", &args, &raw, limit)?;
        let run = |input: String, extra: Value| {
            let mut args = json!({"by": by, "sample_delimiter": "|"});
            for (k, v) in extra.as_object().expect("an object") {
                args[k] = v.clone();
            }
            String::from_utf8(bytes("diff", args, input.as_bytes())).expect("text")
        };
        let input = format!("{a}|{b}");
        let full = run(input.clone(), json!({}));
        if by == "line" {
            // Without the `+` lines, and every prefix dropped, it is the
            // first sample; without the `-` lines the second.
            let side = |skip: char| {
                full.split('\n')
                    .filter(|l| !l.starts_with(skip))
                    .map(|l| &l[l.len().min(1)..])
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            prop_assert_eq!(side('+'), a.clone());
            prop_assert_eq!(side('-'), b.clone());
        } else {
            let (first, second, _) = undo_inline(&full);
            prop_assert_eq!(first, a.clone());
            prop_assert_eq!(second, b.clone());
            // Without the removed text the markers hold the second sample.
            let added_only = run(input.clone(), json!({"show_removed": false}));
            prop_assert_eq!(added_only.replace("{+", "").replace("+}", ""), b.clone());
        }
        // Nothing shown at all.
        prop_assert_eq!(
            run(input, json!({"show_added": false, "show_removed": false, "show_subtraction": true})),
            ""
        );
        // Identical samples: no markers.
        let same = run(format!("{a}|{a}"), json!({}));
        if by == "line" {
            prop_assert!(same.split('\n').all(|l| l.starts_with(' ')));
        } else {
            prop_assert_eq!(same, a);
        }
    }
}

// ---- head, tail ----

#[test]
fn head_and_tail_keep_a_stretch_of_the_input() {
    let fields = |id: &str, n: i64| {
        String::from_utf8(bytes(
            id,
            json!({"delimiter": ",", "number": n}),
            b"a,b,c,d",
        ))
        .expect("text")
    };
    assert_eq!(fields("head", 2), "a,b");
    assert_eq!(fields("head", -1), "a,b,c");
    assert_eq!(fields("tail", 2), "c,d");
    assert_eq!(fields("tail", -1), "b,c,d");
    assert_eq!(fields("head", 0), "");
    assert_eq!(fields("tail", 0), "");
    assert_eq!(fields("head", -4), "");
    assert_eq!(fields("tail", -4), "");
    assert_eq!(fields("head", 1_000_000_000), "a,b,c,d");
    assert_eq!(fields("tail", 1_000_000_000), "a,b,c,d");
    assert_eq!(fields("head", -1_000_000_000), "");
    assert_eq!(fields("tail", -1_000_000_000), "");
    // The default is 10 lines.
    let lines = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12";
    assert_eq!(
        bytes("head", json!({}), lines.as_bytes()),
        b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10"
    );
    assert_eq!(
        bytes("tail", json!({}), lines.as_bytes()),
        b"3\n4\n5\n6\n7\n8\n9\n10\n11\n12"
    );
    // A longer delimiter, and none (characters).
    assert_eq!(
        bytes(
            "head",
            json!({"delimiter": "\\r\\n", "number": 1}),
            b"a\r\nb\nc\r\nd"
        ),
        b"a"
    );
    assert_eq!(
        bytes(
            "tail",
            json!({"delimiter": "\\r\\n", "number": 2}),
            b"a\r\nb\nc\r\nd"
        ),
        b"b\nc\r\nd"
    );
    assert_eq!(
        bytes(
            "head",
            json!({"delimiter": "", "number": 2}),
            "héllo".as_bytes()
        ),
        "hé".as_bytes()
    );
    assert_eq!(
        bytes(
            "tail",
            json!({"delimiter": "", "number": -1}),
            "héllo".as_bytes()
        ),
        "éllo".as_bytes()
    );
    for id in ["head", "tail"] {
        assert_eq!(bytes(id, json!({}), b""), b"", "{id}");
        assert_eq!(bytes(id, json!({"delimiter": ""}), b""), b"", "{id}");
    }
}

#[test]
fn head_and_tail_count_the_empty_item_after_a_trailing_delimiter() {
    // As CyberChef (it splits and joins): "a\nb\n" is the three items a, b
    // and an empty one, where the UNIX utilities see two lines.
    assert_eq!(bytes("head", json!({"number": 2}), b"a\nb\n"), b"a\nb");
    assert_eq!(bytes("head", json!({"number": 3}), b"a\nb\n"), b"a\nb\n");
    assert_eq!(bytes("tail", json!({"number": 1}), b"a\nb\n"), b"");
    assert_eq!(bytes("tail", json!({"number": 2}), b"a\nb\n"), b"b\n");
    assert_eq!(bytes("head", json!({"number": -1}), b"a\nb\n"), b"a\nb");
}

#[test]
fn head_and_tail_are_byte_exact_caps_and_cancellation() {
    let input = b"\xFFa\n\xC3\nb\xFE\n\x80";
    assert_eq!(bytes("head", json!({"number": 2}), input), b"\xFFa\n\xC3");
    assert_eq!(bytes("tail", json!({"number": 2}), input), b"b\xFE\n\x80");
    assert_eq!(
        bytes(
            "head",
            json!({"number": -1, "delimiter": {"hex": "c3"}}),
            input
        ),
        b"\xFFa\n"
    );
    for id in ["head", "tail"] {
        let e = build_err(id, json!({"number": 1_000_000_001i64}));
        assert_eq!(
            e.to_string(),
            "number: expected a whole number from -1000000000 to 1000000000",
            "{id}"
        );
        assert_eq!(e.key(), Some("number"));
        assert!((lookup(id).expect("registered").build)(&json!({"number": "3"})).is_err());
        let h = op(id, json!({"number": 2}));
        assert_eq!(h.apply_within(b"a\nb\nc", 3).unwrap().len(), 3, "{id}");
        assert_eq!(
            h.apply_within(b"a\nb\nc", 2),
            Err(OpError::OutputTooLarge { limit: 2 }),
            "{id}"
        );
        // Up to two passes over the input.
        assert_eq!(h.cost(1 << 20).work, 2 * Cost::linear(1 << 20).work);
        assert_eq!(h.cost(1 << 20).memory, 0);
        let big = b"a\n".repeat(64 * 1024);
        for n in [5, -5, 100_000] {
            let h = op(id, json!({"number": n}));
            assert_eq!(
                cancelled(|cx| h.run(&big, cx)),
                Err(OpError::Cancelled),
                "{id} {n}"
            );
        }
    }
}

// ---- pad-lines ----

fn padded(args: Value, input: &str) -> String {
    String::from_utf8(bytes("pad-lines", args, input.as_bytes())).expect("text")
}

#[test]
fn pad_lines_adds_characters_to_every_line() {
    // The defaults are CyberChef's: five spaces at the start.
    assert_eq!(padded(json!({}), "a\nbc"), "     a\n     bc");
    assert_eq!(
        padded(
            json!({"position": "end", "length": 2, "character": "-"}),
            "a\nbc"
        ),
        "a--\nbc--"
    );
    // A longer pad text is taken in turn and cut to the length, as
    // JavaScript's padStart and padEnd do.
    assert_eq!(padded(json!({"character": "ab"}), "x"), "ababax");
    assert_eq!(
        padded(
            json!({"character": "abc", "position": "end", "length": 7}),
            "x"
        ),
        "xabcabca"
    );
    // Length counts characters, not bytes.
    assert_eq!(padded(json!({"character": "é", "length": 2}), "x"), "ééx");
    assert_eq!(padded(json!({"character": "aé", "length": 3}), "x"), "aéax");
    assert_eq!(padded(json!({"character": "\\t", "length": 1}), "x"), "\tx");
    // Nothing to add.
    assert_eq!(padded(json!({"character": ""}), "a\nb"), "a\nb");
    assert_eq!(padded(json!({"length": 0}), "a\nb"), "a\nb");
    // Every line, the empty ones too (CyberChef: the same).
    assert_eq!(padded(json!({"length": 1, "character": "."}), ""), ".");
    assert_eq!(
        padded(json!({"length": 1, "character": "."}), "a\n\nb\n"),
        ".a\n.\n.b\n."
    );
    // A carriage return is part of its line.
    assert_eq!(
        padded(
            json!({"length": 1, "character": ".", "position": "end"}),
            "a\r\nb"
        ),
        "a\r.\nb."
    );
}

#[test]
fn pad_lines_is_byte_exact_on_non_utf8_bytes() {
    assert_eq!(
        bytes(
            "pad-lines",
            json!({"length": 2, "character": "\\xFF"}),
            b"\xFE\n\xC3"
        ),
        b"\xFF\xFF\xFE\n\xFF\xFF\xC3"
    );
    // In the pad text a stray byte is one character.
    assert_eq!(
        bytes(
            "pad-lines",
            json!({"length": 3, "character": {"hex": "c3 a9 ff"}}),
            b"x"
        ),
        b"\xC3\xA9\xFF\xC3\xA9x"
    );
}

#[test]
fn pad_lines_caps_cost_and_cancellation() {
    assert_eq!(
        build_err("pad-lines", json!({"length": 1_000_001})).to_string(),
        "length: expected a whole number from 0 to 1000000"
    );
    assert_eq!(
        build_err("pad-lines", json!({"length": -1})).key(),
        Some("length")
    );
    assert_eq!(
        build_err("pad-lines", json!({"character": "a".repeat(17)})).to_string(),
        "character: over 16 bytes"
    );
    op("pad-lines", json!({"character": "a".repeat(16)}));
    // The largest length builds and is stopped by the output cap at once.
    let p = op("pad-lines", json!({"length": 1_000_000}));
    assert_eq!(p.apply_within(b"a", 1_000_001).unwrap().len(), 1_000_001);
    assert_eq!(
        p.apply_within(b"a", 1_000_000),
        Err(OpError::OutputTooLarge { limit: 1_000_000 })
    );
    assert_eq!(
        p.apply(&b"\n".repeat(1000)),
        Err(OpError::OutputTooLarge {
            limit: crate::ops::MAX_OUTPUT
        })
    );
    // The declared work grows with the padding every line could get, up
    // to the largest output.
    let p = op("pad-lines", json!({"length": 1000}));
    assert_eq!(p.cost(0).work, 1 + 1000 / 64);
    assert_eq!(p.cost(6400).work, 101 + 6401 * 1000 / 64);
    assert_eq!(
        p.cost(1 << 20).work,
        Cost::linear(1 << 20).work + (64 << 20) / 64
    );
    assert_eq!(
        op("pad-lines", json!({"length": 0})).cost(1 << 20),
        Cost::linear(1 << 20)
    );
    assert_eq!(
        op("pad-lines", json!({"length": 3, "character": "é"}))
            .cost(63)
            .work,
        1 + 64 * 6 / 64
    );
    let p = op("pad-lines", json!({}));
    let big = b"a\n".repeat(64 * 1024);
    assert_eq!(cancelled(|cx| p.run(&big, cx)), Err(OpError::Cancelled));
}

proptest! {
    #[test]
    fn head_and_tail_never_panic_and_split_the_input_between_them(
        input in any_input(),
        delimiter in any_delimiter(),
        number in prop_oneof![-12i64..12, -1_000_000_000i64..=1_000_000_000],
        limit in 0usize..200,
    ) {
        let args = json!({"delimiter": delimiter, "number": number});
        let head = exercise("head", &args, &input, limit)?.expect("head takes any bytes");
        let tail = exercise("tail", &args, &input, limit)?.expect("tail takes any bytes");
        // Head n and Tail -n share the input out between them, and so do
        // Head -n and Tail n: one delimiter lies between the two parts.
        let other = json!({"delimiter": delimiter, "number": -number});
        let rest_of_head = bytes("tail", other.clone(), &input);
        let rest_of_tail = bytes("head", other, &input);
        if number != 0 {
            for (first, second) in [(&head, &rest_of_head), (&rest_of_tail, &tail)] {
                if first.len() + second.len() == input.len() {
                    // Characters, or one of the parts is everything.
                    prop_assert_eq!([&first[..], &second[..]].concat(), input.clone());
                } else {
                    let between = &input[first.len()..input.len() - second.len()];
                    prop_assert!(input.starts_with(first) && input.ends_with(second));
                    prop_assert_eq!(between, &delimiter_bytes(&delimiter)[..], "one delimiter");
                }
            }
        } else {
            prop_assert_eq!(&head, b"");
            prop_assert_eq!(&tail, b"");
        }
    }

    #[test]
    fn pad_lines_never_panics_and_pads_every_line(
        input in any_input(),
        end: bool,
        length in prop_oneof![3 => 0i64..9, 1 => 0i64..=1_000_000],
        pad in prop_oneof![
            Just(json!(" ")),
            Just(json!("")),
            Just(json!("ab")),
            Just(json!({"utf8": "é-"})),
            prop::collection::vec(any::<u8>(), 0..5).prop_map(|b| {
                json!({"hex": b.iter().map(|x| format!("{x:02x}")).collect::<String>()})
            }),
        ],
        limit in 0usize..200,
    ) {
        let position = if end { "end" } else { "start" };
        let args = json!({"position": position, "length": length, "character": pad});
        exercise("pad-lines", &args, &input, limit)?;
        // With a one-byte pad every line grows by exactly `n` of it.
        let n = usize::try_from(length % 7).expect("small");
        let out = bytes(
            "pad-lines",
            json!({"position": position, "length": n, "character": "\\x00"}),
            &input,
        );
        let zeros = vec![0u8; n];
        let want: Vec<Vec<u8>> = input
            .split(|b| *b == b'\n')
            .map(|line| if end { [line, &zeros].concat() } else { [&zeros, line].concat() })
            .collect();
        prop_assert_eq!(out, want.join(&b"\n"[..]));
    }
}
