//! Known-answer tests for the text operations.

use serde_json::{json, Value};

use crate::ops::lookup;

fn text(id: &str, args: Value, input: &str) -> String {
    let op = (lookup(id).expect("registered").build)(&args).expect("builds");
    String::from_utf8(op.apply(input.as_bytes()).expect("applies")).expect("text out")
}

/// A long pattern is charged more than a short one, as `filter` charges its
/// own (TX-T1R should-fix 9: find-replace was charged linearly whatever
/// the pattern).
#[test]
fn find_replace_charges_by_pattern_size_as_filter_does() {
    let build =
        |id: &str, args: Value| (lookup(id).expect("registered").build)(&args).expect("builds");
    let long = "a|".repeat(300) + "b";
    let replace = build("find-replace", json!({"find": long, "regex": true}));
    let filter = build("filter", json!({"pattern": {"regex": long}}));
    assert_eq!(replace.cost(1000), filter.cost(1000));
    assert!(
        replace.cost(1000).work
            > build("find-replace", json!({"find": "a", "regex": true}))
                .cost(1000)
                .work
    );
    // An empty Find passes the input through: linear.
    assert_eq!(
        build("find-replace", json!({})).cost(1000),
        crate::ops::Cost::linear(1000)
    );
}

#[test]
fn find_replace_plain_is_literal() {
    assert_eq!(
        text(
            "find-replace",
            json!({"find": ".", "replace": "-"}),
            "a.b.c"
        ),
        "a-b-c"
    );
}

#[test]
fn find_replace_regex_groups() {
    assert_eq!(
        text(
            "find-replace",
            json!({"find": r"(\w+)@(\w+)", "replace": "$2 at $1", "regex": true}),
            "user@host"
        ),
        "host at user"
    );
}

#[test]
fn upper_case_full_unicode_mapping() {
    // Unicode SpecialCasing: U+00DF upper-cases to "SS".
    assert_eq!(text("upper-case", json!({}), "straße"), "STRASSE");
    assert_eq!(text("upper-case", json!({"ascii_only": true}), "aé"), "Aé");
}

#[test]
fn lower_case_known_answers() {
    assert_eq!(text("lower-case", json!({}), "ÀB"), "àb");
    assert_eq!(text("lower-case", json!({"ascii_only": true}), "ÀB"), "Àb");
}

// ---- CyberChef's options on the operations that existed (TX-T4) ----

fn raw(id: &str, args: Value, input: &[u8]) -> Vec<u8> {
    let op = (lookup(id).expect("registered").build)(&args).expect("builds");
    op.apply(input).expect("applies")
}

fn refusal(id: &str, args: Value) -> crate::ops::ArgsError {
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

#[test]
fn upper_case_scopes() {
    let scope = |scope: &str, input: &str| text("upper-case", json!({ "scope": scope }), input);
    assert_eq!(scope("all", "hello wORLD"), "HELLO WORLD");
    assert_eq!(
        scope("word", "hello wORLD foo_bar 2nd x-ray"),
        "Hello WORLD Foo_bar 2nd X-Ray"
    );
    assert_eq!(
        scope(
            "sentence",
            "hello world. this is. a test.no space\nnew line"
        ),
        "Hello world. This is. A test.No space\nnew line"
    );
    assert_eq!(
        scope("paragraph", "one two. three\n  four\nfive\n\n six"),
        "One two. three\n  Four\nFive\n\n Six"
    );
    // Whitespace may come before the first word; anything else in between
    // (a quote) means no letter is mapped, as in CyberChef.
    assert_eq!(
        scope("sentence", "  hello. \"quoted\". end"),
        "  Hello. \"quoted\". End"
    );
    assert_eq!(scope("paragraph", "\"a\nb"), "\"a\nB");
    for s in ["all", "word", "sentence", "paragraph"] {
        assert_eq!(scope(s, ""), "", "{s}");
    }
    // The default is every letter, as before the scope existed.
    assert_eq!(text("upper-case", json!({}), "a b"), "A B");
    assert_eq!(
        refusal("upper-case", json!({"scope": "line"})).to_string(),
        "scope: expected one of \"all\", \"word\", \"sentence\", \"paragraph\""
    );
    // Lower case has no scope (CyberChef's has none either).
    assert_eq!(
        refusal("lower-case", json!({"scope": "word"})).to_string(),
        "unknown argument \"scope\""
    );
}

#[test]
fn upper_case_word_scope_differs_from_cyberchef_outside_ascii() {
    // CyberChef's word is JavaScript's ASCII \w, so in "école" it takes the
    // "c" after the "é" for the start of a word and gives "éCole". HEXE's
    // word is letters, digits and _ in any script.
    assert_eq!(
        text("upper-case", json!({"scope": "word"}), "école élan"),
        "École Élan"
    );
    // The full mapping applies to the one letter: ß becomes SS.
    assert_eq!(
        text("upper-case", json!({"scope": "word"}), "ßx straße"),
        "SSx Straße"
    );
    // ASCII only maps a-z alone; the word is still found.
    assert_eq!(
        text(
            "upper-case",
            json!({"scope": "word", "ascii_only": true}),
            "école apple"
        ),
        "école Apple"
    );
}

#[test]
fn upper_case_scopes_pass_stray_bytes_through_and_stop_at_the_cap() {
    assert_eq!(
        raw("upper-case", json!({"scope": "word"}), b"\xFFabc d\xC3ef"),
        b"\xFFAbc D\xC3Ef"
    );
    // A stray byte is neither whitespace nor a word character: it ends the
    // start of a sentence.
    assert_eq!(
        raw(
            "upper-case",
            json!({"scope": "sentence"}),
            b"\xFFabc. def.\xFE ghi"
        ),
        b"\xFFabc. Def.\xFE ghi"
    );
    // `ŉ` (2 bytes) becomes `ʼN` (3 bytes).
    let op = (lookup("upper-case").expect("registered").build)(&json!({"scope": "word"}))
        .expect("builds");
    assert_eq!(
        op.apply_within("ŉ a".as_bytes(), 5).expect("fits"),
        "ʼN A".as_bytes()
    );
    assert_eq!(
        op.apply_within("ŉ a".as_bytes(), 4),
        Err(crate::ops::OpError::OutputTooLarge { limit: 4 })
    );
}

// CyberChef's own "Find / Replace" pair is in testdata/cyberchef/text.toml
// (run by `utils_tests::cyberchef_text_test_pairs`).

#[test]
fn find_replace_multiline_and_dot_all() {
    let re = |find: &str, extra: Value, input: &str| {
        let mut args = json!({"find": find, "replace": ">", "regex": true});
        for (k, v) in extra.as_object().expect("an object") {
            args[k] = v.clone();
        }
        text("find-replace", args, input)
    };
    // Off by default (HEXE's behaviour before the options existed;
    // CyberChef's default for Multiline matching is on).
    assert_eq!(re("^", json!({}), "a\nb"), ">a\nb");
    assert_eq!(re("^", json!({"multiline": true}), "a\nb"), ">a\n>b");
    assert_eq!(re("b$", json!({}), "ab\nab"), "ab\na>");
    assert_eq!(re("b$", json!({"multiline": true}), "ab\nab"), "a>\na>");
    assert_eq!(re("a.b", json!({}), "a\nb a-b"), "a\nb >");
    assert_eq!(re("a.b", json!({"dot_all": true}), "a\nb a-b"), "> >");
    // They are regex options: a plain Find is not touched by them.
    assert_eq!(
        text(
            "find-replace",
            json!({"find": "^", "replace": ">", "multiline": true, "dot_all": true}),
            "a^b\n^"
        ),
        "a>b\n>"
    );
}

#[test]
fn find_replace_extended_reads_escapes_in_plain_text() {
    let plain = json!({"find": "\\t", "replace": "\\n"});
    assert_eq!(text("find-replace", plain, "a\tb\\tc"), "a\tb\\nc");
    let extended = json!({"find": "\\t", "replace": "\\n", "extended": true});
    assert_eq!(text("find-replace", extended, "a\tb\\tc"), "a\nb\\tc");
    // Any byte can be named, in both fields.
    assert_eq!(
        raw(
            "find-replace",
            json!({"find": "\\xFF\\x00", "replace": "\\xFE", "extended": true}),
            b"a\xFF\x00b\xFF"
        ),
        b"a\xFEb\xFF"
    );
    // Text stays text: ignoring case and whole word work on characters.
    assert_eq!(
        text(
            "find-replace",
            json!({"find": "é\\n", "replace": "-", "extended": true, "case_sensitive": false}),
            "É\né\n"
        ),
        "--"
    );
    assert_eq!(
        text(
            "find-replace",
            json!({"find": "a.b", "replace": "$1", "extended": true, "whole_word": true}),
            "a.b xa.b axb"
        ),
        "$1 xa.b axb"
    );
    // A bad escape is refused under its field, with its position.
    let e = refusal("find-replace", json!({"find": "a\\q", "extended": true}));
    assert_eq!(e.to_string(), "find: escaped: unknown escape at 1");
    assert_eq!(e.key(), Some("find"));
    let e = refusal(
        "find-replace",
        json!({"find": "a", "replace": "\\x4", "extended": true}),
    );
    assert_eq!(e.to_string(), "replace: escaped: unknown escape at 0");
    assert_eq!(e.key(), Some("replace"));
    let e = refusal("find-replace", json!({"replace": "\\q", "extended": true}));
    assert_eq!(e.key(), Some("replace"));
    // In regex mode the escapes are the regex's own; Extended adds nothing.
    assert_eq!(
        text(
            "find-replace",
            json!({"find": "\\t", "replace": "\\n", "regex": true, "extended": true}),
            "a\tb"
        ),
        "a\nb"
    );
    let spec = lookup("find-replace").expect("registered");
    assert_eq!(
        spec.summarize(
            &json!({"find": "a", "replace": "b", "multiline": true, "dot_all": true, "extended": true})
        ),
        "\"a\" → b · multiline · dot all · extended"
    );
}

mod properties {
    use proptest::prelude::*;
    use serde_json::json;

    use crate::ops::lookup;

    proptest! {
        #[test]
        fn extended_find_replace_is_a_byte_replace(
            hay in prop::collection::vec(prop::sample::select(&b"ab\n\xFF\xC3\xA9"[..]), 0..40),
            needle in prop::collection::vec(prop::sample::select(&b"ab\n\xFF\xC3\xA9"[..]), 1..3),
            with in prop::collection::vec(any::<u8>(), 0..3),
            limit in 0usize..80,
        ) {
            let escaped = |bytes: &[u8]| bytes.iter().map(|b| format!("\\x{b:02x}")).collect::<String>();
            let op = (lookup("find-replace").expect("registered").build)(
                &json!({"find": escaped(&needle), "replace": escaped(&with), "extended": true}),
            )
            .expect("builds");
            // Non-overlapping occurrences, left to right.
            let mut want = Vec::new();
            let mut rest = &hay[..];
            while let Some(at) = rest.windows(needle.len()).position(|w| w == needle) {
                want.extend_from_slice(&rest[..at]);
                want.extend_from_slice(&with);
                rest = &rest[at + needle.len()..];
            }
            want.extend_from_slice(rest);
            prop_assert_eq!(op.apply(&hay).expect("applies"), want.clone());
            match op.apply_within(&hay, limit) {
                Ok(out) => prop_assert!(out.len() <= limit && out == want),
                Err(_) => prop_assert!(want.len() > limit),
            }
        }

        #[test]
        fn find_replace_options_never_panic(
            hay in prop::collection::vec(any::<u8>(), 0..60),
            find in "[ab.^$\\\\nx()*é]{0,6}",
            replace in "[ab$1\\\\nx]{0,4}",
            flags in prop::collection::vec(any::<bool>(), 6),
        ) {
            let args = json!({"find": find, "replace": replace, "regex": flags[0],
                "case_sensitive": flags[1], "whole_word": flags[2], "multiline": flags[3],
                "dot_all": flags[4], "extended": flags[5]});
            match (lookup("find-replace").expect("registered").build)(&args) {
                Ok(op) => {
                    let _ = op.apply(&hay);
                    if let Ok(out) = op.apply_within(&hay, 20) {
                        prop_assert!(out.len() <= 20);
                    }
                }
                Err(e) => prop_assert!(e.key().is_some(), "{e}"),
            }
        }

        #[test]
        fn upper_case_scopes_never_panic_and_only_change_case(
            raw in prop::collection::vec(any::<u8>(), 0..80),
            ascii in "[a-zA-Z0-9 .\\n_\"-]{0,60}",
            scope in prop::sample::select(vec!["all", "word", "sentence", "paragraph"]),
            ascii_only: bool,
            limit in 0usize..100,
        ) {
            let op = (lookup("upper-case").expect("registered").build)(
                &json!({"scope": scope, "ascii_only": ascii_only}),
            )
            .expect("builds");
            let full = op.apply(&raw).expect("any bytes");
            match op.apply_within(&raw, limit) {
                Ok(out) => prop_assert!(out.len() <= limit && out == full),
                Err(_) => prop_assert!(full.len() > limit),
            }
            // ASCII text keeps its length and its letters.
            let out = op.apply(ascii.as_bytes()).expect("text");
            prop_assert!(out.eq_ignore_ascii_case(ascii.as_bytes()));
            // What the scope maps, All maps too; no letter is lowered.
            for (a, b) in ascii.bytes().zip(&out) {
                prop_assert!(*b == a || *b == a.to_ascii_uppercase());
            }
            // A second pass changes nothing.
            prop_assert_eq!(op.apply(&out).expect("text"), out);
        }
    }
}
