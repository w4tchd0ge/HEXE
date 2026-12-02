//! Known-answer, parity and hostile-input tests for the format operations
//! (TX-T16): JSON beautify/minify, XML beautify/minify, SQL beautify/minify.
//!
//! No standard fixes how a beautifier lays code out, so the reference is
//! CyberChef: its own test pairs are quoted in
//! `ops/testdata/cyberchef/formats.toml` and run by
//! [`cyberchef_format_test_pairs`]. Where upstream has no pair, the expected
//! bytes are worked out by hand from the formats' grammars (RFC 8259 for
//! JSON, XML 1.0 for XML) and from CyberChef's documented behaviour; every
//! deliberate difference says so in its test.

use std::sync::atomic::AtomicBool;

use proptest::prelude::*;
use serde_json::{json, Value};

use crate::ops::{lookup, ArgsError, OpCx, OpError, OpRegistry, Operation};
use crate::recipe::{op_from_toml_table, Profile, Recipe, RunLimits, RunStatus};

/// Cases in `testdata/cyberchef/formats.toml`.
const CYBERCHEF_CASES: usize = 24;

fn op(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn text(id: &str, args: Value, input: &str) -> String {
    let out = op(id, args)
        .apply(input.as_bytes())
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    String::from_utf8(out).expect("text out")
}

fn run_err(id: &str, args: Value, input: &[u8]) -> OpError {
    op(id, args).apply(input).expect_err("refused")
}

fn build_err(id: &str, args: Value) -> ArgsError {
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

#[test]
fn cyberchef_format_test_pairs() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/formats.toml")).expect("valid TOML");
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

// ---- JSON -------------------------------------------------------------------

const PRETTY: &str = "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {}\n}";

/// RFC 8259 §13's first example (an object with nested members and an
/// array), minified by hand: whitespace between tokens is the only change.
const RFC8259_EXAMPLE: &str = r#"{
      "Image": {
          "Width":  800,
          "Height": 600,
          "Title":  "View from 15th Floor",
          "Thumbnail": {
              "Url":    "http://www.example.com/image/481989943",
              "Height": 125,
              "Width":  100
          },
          "Animated" : false,
          "IDs": [116, 943, 234, 38793]
        }
      }"#;

#[test]
fn json_beautify_two_spaces() {
    assert_eq!(
        text("json-beautify", json!({}), r#"{"a":[1,2],"b":{}}"#),
        PRETTY
    );
}

#[test]
fn json_minify_known_answer() {
    assert_eq!(
        text("json-minify", json!({}), PRETTY),
        r#"{"a":[1,2],"b":{}}"#
    );
}

#[test]
fn json_rfc8259_example_minifies_and_sorts() {
    // Source: RFC 8259 §13, the first example.
    assert_eq!(
        text("json-minify", json!({}), RFC8259_EXAMPLE),
        r#"{"Image":{"Width":800,"Height":600,"Title":"View from 15th Floor","Thumbnail":{"Url":"http://www.example.com/image/481989943","Height":125,"Width":100},"Animated":false,"IDs":[116,943,234,38793]}}"#
    );
    let sorted = text(
        "json-beautify",
        json!({"sort_keys": true, "custom_indent": " "}),
        RFC8259_EXAMPLE,
    );
    assert_eq!(
        text("json-minify", json!({}), &sorted),
        r#"{"Image":{"Animated":false,"Height":600,"IDs":[116,943,234,38793],"Thumbnail":{"Height":125,"Url":"http://www.example.com/image/481989943","Width":100},"Title":"View from 15th Floor","Width":800}}"#
    );
}

#[test]
fn numbers_and_strings_are_kept_verbatim() {
    let src = r#"{"n":1.0,"big":12345678901234567890,"s":"é"}"#;
    assert_eq!(text("json-minify", json!({}), src), src);
}

#[test]
fn json_defaults_are_unchanged() {
    // Design decision 12: CyberChef's 4-space default is reached by an
    // argument; hexe's default stays 2 spaces, unsorted.
    assert_eq!(
        text("json-beautify", json!({}), r#"{"b":1,"a":2}"#),
        "{\n  \"b\": 1,\n  \"a\": 2\n}"
    );
    assert_eq!(
        text("json-beautify", json!({"indent": "4"}), "[1]"),
        "[\n    1\n]"
    );
}

#[test]
fn json_custom_indent_replaces_the_choice_and_is_capped() {
    assert_eq!(
        text(
            "json-beautify",
            json!({"indent": "4", "custom_indent": "-->"}),
            "[1]"
        ),
        "[\n-->1\n]"
    );
    assert_eq!(
        text(
            "json-beautify",
            json!({"custom_indent": {"hex": "09 09"}}),
            "[1]"
        ),
        "[\n\t\t1\n]"
    );
    let ten = "0123456789";
    assert!(text("json-beautify", json!({ "custom_indent": ten }), "[1]").contains(ten));
    let e = build_err("json-beautify", json!({"custom_indent": "01234567890"}));
    assert_eq!(e.key(), Some("custom_indent"));
}

#[test]
fn json_sort_keys_compares_utf16_units_and_keeps_duplicates() {
    // Escapes are decoded before comparing: "\u0041" is "A" (0x41) and
    // sorts before "B"; U+FF21 sorts after U+1F600's high surrogate D83D
    // as JavaScript compares code units, not code points.
    let src = "{\"B\":1,\"\\u0041\":2,\"\u{FF21}\":3,\"\u{1F600}\":4,\"B\":5}";
    assert_eq!(
        text("json-beautify", json!({"sort_keys": true}), src),
        "{\n  \"\\u0041\": 2,\n  \"B\": 1,\n  \"B\": 5,\n  \"\u{1F600}\": 4,\n  \"\u{FF21}\": 3\n}"
    );
}

#[test]
fn json_sort_keys_differs_from_cyberchef_for_integer_like_keys() {
    // CyberChef sorts "10" < "2" < "a" but then rebuilds a JavaScript
    // object, which lists integer-like keys first in numeric order:
    // {"2":…,"10":…,"a":…}. hexe keeps the plain string order.
    assert_eq!(
        text(
            "json-minify",
            json!({}),
            &text(
                "json-beautify",
                json!({"sort_keys": true}),
                r#"{"a":0,"2":0,"10":0}"#
            )
        ),
        r#"{"10":0,"2":0,"a":0}"#
    );
}

#[test]
fn json_empty_input_is_empty_output() {
    // CyberChef's "JSON Minify: ''" / "JSON Beautify: space, ''"; only an
    // empty input: whitespace alone is still not JSON.
    assert_eq!(text("json-minify", json!({}), ""), "");
    assert_eq!(text("json-beautify", json!({}), ""), "");
    assert!(matches!(
        run_err("json-minify", json!({}), b"  "),
        OpError::Json(_)
    ));
}

#[test]
fn json_sorted_output_respects_the_cap() {
    let src = format!(
        "{{{}}}",
        (0..200)
            .rev()
            .map(|i| format!("\"k{i:03}\":{i}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let beautify = op("json-beautify", json!({"sort_keys": true}));
    let full = beautify.apply(src.as_bytes()).expect("fits");
    assert_eq!(
        beautify.apply_within(src.as_bytes(), full.len()),
        Ok(full.clone())
    );
    assert_eq!(
        beautify.apply_within(src.as_bytes(), full.len() - 1),
        Err(OpError::OutputTooLarge {
            limit: full.len() - 1
        })
    );
}

/// JSON text with random whitespace between tokens, keys from a small set
/// (so duplicates and escapes occur).
fn json_text() -> impl Strategy<Value = String> {
    let ws = prop::sample::select(vec!["", " ", "\n", "\t ", "\r\n  "]);
    let key = prop::sample::select(vec!["a", "b", "\\u0061", "B", "é", "😀", "", "10", "2"]);
    let leaf = prop_oneof![
        Just("null".to_owned()),
        Just("true".to_owned()),
        Just("1.0".to_owned()),
        Just("-0".to_owned()),
        Just("2.5E+10".to_owned()),
        "[a-zA-Z0-9 ßé😀]{0,6}".prop_map(|s| format!("\"{s}\"")),
    ];
    leaf.prop_recursive(4, 32, 4, move |inner| {
        let ws = ws.clone();
        prop_oneof![
            prop::collection::vec((inner.clone(), ws.clone()), 0..4).prop_map(|items| {
                let body: Vec<String> = items
                    .into_iter()
                    .map(|(v, w)| format!("{w}{v}{w}"))
                    .collect();
                format!("[{}]", body.join(","))
            }),
            prop::collection::vec((key.clone(), inner, ws), 0..4).prop_map(|items| {
                let body: Vec<String> = items
                    .into_iter()
                    .map(|(k, v, w)| format!("{w}\"{k}\"{w}:{w}{v}{w}"))
                    .collect();
                format!("{{{}}}", body.join(","))
            }),
        ]
    })
}

/// Runs `id` with `args` on `input` under `limit` and checks the cap: the
/// output fits, or the error names the cap and the uncapped output is
/// larger; a capped success is the uncapped output.
fn exercise(id: &str, args: &Value, input: &[u8], limit: usize) -> Result<(), TestCaseError> {
    let built = match (lookup(id).expect("registered").build)(args) {
        Ok(built) => built,
        Err(e) => {
            prop_assert!(e.key().is_some(), "{id}: {e}");
            return Ok(());
        }
    };
    let full = built.apply(input);
    match built.apply_within(input, limit) {
        Ok(out) => {
            prop_assert!(out.len() <= limit, "{id}: over the cap");
            prop_assert_eq!(Some(&out), full.as_ref().ok(), "{}: capped bytes", id);
        }
        Err(OpError::OutputTooLarge { limit: l }) => {
            prop_assert_eq!(l, limit);
            if let Ok(full) = full {
                prop_assert!(full.len() > limit, "{id}: refused under the cap");
            }
        }
        Err(e) => prop_assert_eq!(Err(e), full.map(|_| ()), "{}: capped error", id),
    }
    Ok(())
}

fn any_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..160),
        "[<>/=\"' a-z!?\\[\\]\\-\n\t&;:()*,.0-9]{0,80}".prop_map(String::into_bytes),
    ]
}

proptest! {
    #[test]
    fn json_sorting_is_a_permutation_and_stable(src in json_text()) {
        let min = op("json-minify", json!({}));
        let sorted = op("json-beautify", json!({"sort_keys": true}));
        let once = sorted.apply(src.as_bytes()).expect("valid");
        // Sorting is idempotent, and minify∘beautify is minify for sorted
        // and unsorted layouts alike.
        prop_assert_eq!(sorted.apply(&once).expect("valid"), once.clone());
        let plain = op("json-beautify", json!({})).apply(src.as_bytes()).expect("valid");
        prop_assert_eq!(min.apply(&plain).expect("valid"), min.apply(src.as_bytes()).expect("valid"));
        // Same multiset of bytes as the unsorted layout (members moved, not
        // changed).
        let mut a = once.clone();
        let mut b = plain;
        a.sort_unstable();
        b.sort_unstable();
        prop_assert_eq!(a, b);
    }

    #[test]
    fn json_ops_never_panic_and_respect_the_cap(
        input in any_bytes(),
        sort in any::<bool>(),
        indent in prop::collection::vec(any::<u8>(), 0..11),
        limit in 0usize..200,
    ) {
        let hex: String = indent.iter().map(|b| format!("{b:02x}")).collect();
        exercise(
            "json-beautify",
            &json!({"sort_keys": sort, "custom_indent": {"hex": hex}}),
            &input,
            limit,
        )?;
        exercise("json-minify", &json!({}), &input, limit)?;
    }
}

// ---- XML --------------------------------------------------------------------
//
// Hand-derived from the XML 1.0 grammar (W3C REC-xml, 5th edition): the
// declaration, DOCTYPE, comments and processing instructions are markup
// kept as written; whitespace-only character data between elements of
// element-only content is insignificant (§2.10).

const XML_DOC: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE r>\n<r><a>x</a>  <b>\n</b><c><d/><!--n--></c><?pi data?></r>";

#[test]
fn xml_beautify_known_answer() {
    assert_eq!(
        text("xml-beautify", json!({}), XML_DOC),
        "<?xml version=\"1.0\"?>\n<!DOCTYPE r>\n<r>\n\t<a>x</a>\n\t<b></b>\n\t<c>\n\t\t<d/>\n\t\t<!--n-->\n\t</c>\n\t<?pi data?>\n</r>"
    );
    assert_eq!(
        text(
            "xml-beautify",
            json!({"indent": "  "}),
            "<a><b><c/></b></a>"
        ),
        "<a>\n  <b>\n    <c/>\n  </b>\n</a>"
    );
}

#[test]
fn xml_minify_known_answer() {
    assert_eq!(
        text("xml-minify", json!({}), XML_DOC),
        "<?xml version=\"1.0\"?><!DOCTYPE r><r><a>x</a><b></b><c><d/></c><?pi data?></r>"
    );
    assert_eq!(
        text("xml-minify", json!({"preserve_comments": true}), XML_DOC),
        "<?xml version=\"1.0\"?><!DOCTYPE r><r><a>x</a><b></b><c><d/><!--n--></c><?pi data?></r>"
    );
}

#[test]
fn xml_minify_compacts_tags_but_not_values() {
    assert_eq!(
        text(
            "xml-minify",
            json!({}),
            "<a  x = \"1  2\"\n   y='3 >' ><e  /></a >"
        ),
        "<a x=\"1  2\" y='3 >'><e/></a>"
    );
    // CyberChef only folds the whitespace before `xmlns`.
    assert_eq!(
        text(
            "xml-minify",
            json!({}),
            "<r\n  xmlns=\"u\"\n  xmlns:p=\"v\"/>"
        ),
        "<r xmlns=\"u\" xmlns:p=\"v\"/>"
    );
}

#[test]
fn xml_mixed_content_is_copied_as_written() {
    // CyberChef's vkbeautify gives "<p>Hello \n\t<b>big</b>  world\n</p>"
    // (a line break inside the paragraph's text) and its minifier
    // "<p>Hello <b>big</b>  world</p>"; hexe never touches whitespace in
    // an element that holds text.
    let mixed = "<p>Hello <b>big</b>  world<!--c-->\n</p>";
    assert_eq!(text("xml-beautify", json!({}), mixed), mixed);
    assert_eq!(
        text("xml-minify", json!({}), mixed),
        "<p>Hello <b>big</b>  world\n</p>"
    );
    // CDATA is content: kept with the whitespace around it.
    let cdata = "<r>\n  <x> <![CDATA[ a < b ]]> </x>\n</r>";
    assert_eq!(
        text("xml-minify", json!({}), cdata),
        "<r><x> <![CDATA[ a < b ]]> </x></r>"
    );
    assert_eq!(
        text("xml-beautify", json!({}), cdata),
        "<r>\n\t<x> <![CDATA[ a < b ]]> </x>\n</r>"
    );
}

#[test]
fn xml_entities_and_dtds_are_never_processed() {
    // The classic billion-laughs and external-entity documents: the DTD is
    // copied as text and references stay references.
    let laughs = "<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [\n <!ENTITY lol \"lol\">\n <!ENTITY lol2 \"&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;\">\n <!ENTITY lol3 \"&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;\">\n]>\n<lolz>&lol3;</lolz>";
    let out = text("xml-minify", json!({}), laughs);
    assert!(out.ends_with("]><lolz>&lol3;</lolz>"), "{out}");
    assert!(out.len() < laughs.len());
    let xxe = "<!DOCTYPE r [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>\n<r>&xxe;</r>";
    assert_eq!(
        text("xml-beautify", json!({}), xxe),
        "<!DOCTYPE r [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>\n<r>&xxe;</r>"
    );
}

#[test]
fn xml_bytes_pass_through() {
    let out = op("xml-minify", json!({}))
        .apply(b"\xEF\xBB\xBF<a>\n <b>\xFF\xFE</b>\n</a>\n")
        .expect("formats");
    assert_eq!(out, b"\xEF\xBB\xBF<a><b>\xFF\xFE</b></a>");
    assert_eq!(text("xml-minify", json!({}), ""), "");
    // Text outside any element is kept, trimmed (CyberChef returns
    // anything that is not XML unchanged).
    assert_eq!(text("xml-beautify", json!({}), "  not xml  "), "not xml");
}

#[test]
fn xml_cut_short_is_formatted_as_far_as_it_goes() {
    assert_eq!(
        text("xml-beautify", json!({}), "<a><b><c>x</c>"),
        "<a>\n\t<b>\n\t\t<c>x</c>"
    );
}

#[test]
fn xml_errors_carry_an_offset() {
    let e = run_err("xml-minify", json!({}), b"<a><b></a>");
    let OpError::Invalid { offset, message } = e else {
        panic!("{e:?}")
    };
    assert_eq!(offset, 6);
    assert!(message.starts_with("not well-formed XML"), "{message}");
    assert!(matches!(
        run_err("xml-beautify", json!({}), b"<a></a></b>"),
        OpError::Invalid { .. }
    ));
}

#[test]
fn xml_depth_cap() {
    let ok = format!("{}{}", "<a>".repeat(256), "</a>".repeat(256));
    assert_eq!(text("xml-minify", json!({}), &ok), ok);
    let deep = format!("{}{}", "<a>".repeat(257), "</a>".repeat(257));
    let e = run_err("xml-minify", json!({}), deep.as_bytes());
    assert_eq!(
        e,
        OpError::Invalid {
            offset: 256 * 3,
            message: "XML nested deeper than 256".to_owned()
        }
    );
}

#[test]
fn xml_output_cap_and_cancellation() {
    let beautify = op("xml-beautify", json!({}));
    let full = beautify.apply(XML_DOC.as_bytes()).expect("formats");
    assert_eq!(
        beautify.apply_within(XML_DOC.as_bytes(), full.len()),
        Ok(full.clone())
    );
    assert_eq!(
        beautify.apply_within(XML_DOC.as_bytes(), full.len() - 1),
        Err(OpError::OutputTooLarge {
            limit: full.len() - 1
        })
    );
    let big = "<a>x</a>".repeat(20_000);
    assert_eq!(
        cancelled(|cx| beautify.run(big.as_bytes(), cx)),
        Err(OpError::Cancelled)
    );
    let cost = beautify.cost(1 << 20);
    assert_eq!(cost.memory, 1 << 20);
    assert!(cost.work > (1 << 20) / 64);
}

#[test]
fn xml_indent_is_capped() {
    let e = build_err("xml-beautify", json!({"indent": " ".repeat(65)}));
    assert_eq!(e.key(), Some("indent"));
    assert!((lookup("xml-beautify").expect("registered").build)(
        &json!({"indent": " ".repeat(64)})
    )
    .is_ok());
}

/// A well-formed XML element: names `a`–`c`, optional attributes with
/// spaces in their values, children mixing elements, text, comments, CDATA
/// and whitespace.
fn xml_element() -> impl Strategy<Value = String> {
    let ws = prop::sample::select(vec!["", " ", "\n", "\t", "\r\n  "]);
    let name = prop::sample::select(vec!["a", "b", "c"]);
    let attrs = prop::sample::select(vec!["", " x=\"1 2\"", "\n y = 'v'", " p:q=\"&amp;\"  "]);
    let leaf = (name.clone(), attrs.clone()).prop_map(|(n, a)| format!("<{n}{a}/>"));
    leaf.prop_recursive(5, 48, 5, move |inner| {
        let child = prop_oneof![
            3 => inner,
            1 => "[a-z &;<>]{1,6}".prop_map(|t| t.replace('<', "&lt;").replace('>', "&gt;")),
            1 => Just("<!-- note -->".to_owned()),
            1 => Just("<![CDATA[ x ]]>".to_owned()),
            1 => Just("<?pi  d ?>".to_owned()),
        ];
        (
            name.clone(),
            attrs.clone(),
            prop::collection::vec((child, ws.clone()), 0..4),
        )
            .prop_map(|(n, a, kids)| {
                let body: String = kids.into_iter().map(|(k, w)| format!("{w}{k}")).collect();
                format!("<{n}{a}>{body}</{n} >")
            })
    })
}

proptest! {
    #[test]
    fn xml_minify_after_beautify_is_minify(
        root in xml_element(),
        prolog in prop::sample::select(vec!["", "<?xml version=\"1.0\"?>\n", "<!DOCTYPE a [<!ENTITY e \"x\">]>"]),
        keep in any::<bool>(),
    ) {
        let doc = format!("{prolog}{root}\n");
        let minify = op("xml-minify", json!({"preserve_comments": keep}));
        let beautify = op("xml-beautify", json!({}));
        let m = minify.apply(doc.as_bytes()).expect("well-formed");
        let b = beautify.apply(doc.as_bytes()).expect("well-formed");
        prop_assert_eq!(minify.apply(&b).expect("well-formed"), m.clone());
        prop_assert_eq!(minify.apply(&m).expect("well-formed"), m.clone());
        prop_assert_eq!(beautify.apply(&b).expect("well-formed"), b.clone());
        let again = beautify.apply(&m).expect("well-formed");
        prop_assert_eq!(beautify.apply(&again).expect("well-formed"), again);
        // Nothing but whitespace (and, unless kept, comments) goes.
        let strip = |v: &[u8]| -> Vec<u8> {
            String::from_utf8_lossy(v)
                .replace("<!-- note -->", "")
                .bytes()
                .filter(|c| !c.is_ascii_whitespace())
                .collect()
        };
        prop_assert_eq!(strip(&m), strip(doc.as_bytes()));
        prop_assert_eq!(strip(&b), strip(doc.as_bytes()));
    }

    #[test]
    fn xml_ops_never_panic_and_respect_the_cap(
        input in any_bytes(),
        keep in any::<bool>(),
        indent in prop::collection::vec(any::<u8>(), 0..65),
        limit in 0usize..200,
    ) {
        let hex: String = indent.iter().map(|b| format!("{b:02x}")).collect();
        exercise("xml-beautify", &json!({"indent": {"hex": hex}}), &input, limit)?;
        exercise("xml-minify", &json!({"preserve_comments": keep}), &input, limit)?;
    }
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

// ---- SQL --------------------------------------------------------------------
//
// No standard fixes an SQL layout: sql-beautify is pinned by CyberChef's
// pairs (formats.toml) and the hand-checked layouts below; sql-minify has no
// upstream test, so its answers are derived by hand from CyberChef's
// minifier (vkbeautify's sqlmin: every \s run becomes one space, then the
// first whitespace before "(" and the first before ")" goes).

#[test]
fn sql_beautify_known_answer() {
    assert_eq!(
        text(
            "sql-beautify",
            json!({"indent": "  "}),
            "select a, count(*) from t where b = 'x  y' and c in (1, 2) -- note\ngroup by a order by 2 desc"
        ),
        "select\n  a,\n  count(*)\nfrom\n  t\nwhere\n  b = 'x  y'\n  and c in (1, 2) -- note\ngroup by\n  a\norder by\n  2 desc"
    );
    assert_eq!(
        text("sql-beautify", json!({}), "SELECT a FROM t"),
        "SELECT\n\ta\nFROM\n\tt"
    );
}

#[test]
fn sql_beautify_indent_follows_cyberchef() {
    let layout = |indent: Value| text("sql-beautify", json!({ "indent": indent }), "SELECT a");
    assert_eq!(layout(json!("\\t")), "SELECT\n\ta");
    // Anything but exactly one tab: as many spaces as bytes, 4 when empty.
    assert_eq!(layout(json!("")), "SELECT\n    a");
    assert_eq!(layout(json!("ab")), "SELECT\n  a");
    assert_eq!(layout(json!("\\t\\t")), "SELECT\n  a");
    assert_eq!(
        layout(json!(" ".repeat(16))),
        format!("SELECT\n{}a", " ".repeat(16))
    );
    let e = build_err("sql-beautify", json!({"indent": " ".repeat(17)}));
    assert_eq!(e.key(), Some("indent"));
}

#[test]
fn sql_beautify_refusals() {
    let beautify = op("sql-beautify", json!({}));
    assert_eq!(
        beautify.apply(b"SELECT '\xFF'"),
        Err(OpError::NotUtf8 { offset: 8 })
    );
    // The input cap: at it works, over it is refused before the call.
    let at = format!("SELECT {}", "a".repeat(16 * 1024 - 7));
    assert!(beautify.apply(at.as_bytes()).is_ok());
    let over = format!("{at}a");
    assert!(matches!(
        beautify.apply(over.as_bytes()),
        Err(OpError::Refused(_))
    ));
    // The depth cap, counting ( and CASE outside strings and comments.
    let nest = |n: usize| format!("SELECT {}1{}", "(".repeat(n), ")".repeat(n));
    assert!(beautify.apply(nest(64).as_bytes()).is_ok());
    assert!(matches!(
        beautify.apply(nest(65).as_bytes()),
        Err(OpError::Refused(_))
    ));
    let cases = format!(
        "SELECT {}1{}",
        "CASE WHEN a THEN ".repeat(65),
        " END".repeat(65)
    );
    assert!(matches!(
        beautify.apply(cases.as_bytes()),
        Err(OpError::Refused(_))
    ));
    // A ) inside a string or comment does not close anything.
    let hidden = format!(
        "SELECT {} ')))' /* ) */ {}1",
        "(".repeat(40),
        "(".repeat(40)
    );
    assert!(matches!(
        beautify.apply(hidden.as_bytes()),
        Err(OpError::Refused(_))
    ));
    assert_eq!(
        cancelled(|cx| beautify.run(b"SELECT 1", cx)),
        Err(OpError::Cancelled)
    );
}

#[test]
fn sql_beautify_worst_cases_stay_bounded() {
    // Inputs at the cap that make the formatter re-read the rest of the
    // input per token, or indent every line 64 levels deep.
    let beautify = op("sql-beautify", json!({}));
    for src in [
        "AND ".repeat(4096),
        "a.".repeat(8192),
        "LEFT JOIN x ".repeat(1365),
        format!("{}{}", "(".repeat(64), "a, ".repeat(5000)),
        format!("{}{}", "CASE ".repeat(64), "WHEN a THEN b ".repeat(1100)),
    ] {
        let out = beautify.apply(src.as_bytes()).expect("formats");
        let declared = beautify.cost(src.len());
        assert!(
            out.len() as u64 <= declared.memory,
            "{} > {}",
            out.len(),
            declared.memory
        );
        assert!(declared.work <= crate::ops::UNCANCELLABLE_WORK);
    }
}

#[test]
fn sql_beautify_cost_is_quadratic_and_never_inline() {
    let beautify = op("sql-beautify", json!({}));
    // TX-T2R: n^2/16, sized from the release measurement; the cap keeps
    // one call within the uncancellable ceiling.
    assert_eq!(beautify.cost(16 * 1024).work, (1 << 24) + 257);
    assert!(beautify.cost(16 * 1024).work <= crate::ops::UNCANCELLABLE_WORK);
    assert!(beautify.cost(1).memory > 0);
    assert_eq!(beautify.cost(0).work, 1);
}

#[test]
fn sql_minify_matches_cyberchef_on_plain_queries() {
    // vkbeautify sqlmin, worked by hand: runs collapse; one space before
    // "(" goes.
    assert_eq!(
        text(
            "sql-minify",
            json!({}),
            "SELECT  a,\n\tb\nFROM t\r\nWHERE x IN (1, 2)"
        ),
        "SELECT a, b FROM t WHERE x IN(1, 2)"
    );
    // Leading and trailing whitespace goes. CyberChef: " SELECT 1 " (one
    // space each side); hexe trims, so minify ∘ beautify = minify.
    assert_eq!(text("sql-minify", json!({}), "\n  SELECT 1 \n"), "SELECT 1");
    // JavaScript's \s includes NBSP, ideographic space and the BOM.
    assert_eq!(
        text(
            "sql-minify",
            json!({}),
            "a\u{A0}\u{3000}b\u{FEFF}c\u{2003}d"
        ),
        "a b c d"
    );
    assert_eq!(text("sql-minify", json!({}), ""), "");
}

#[test]
fn sql_minify_differs_from_cyberchef_where_it_would_change_meaning() {
    // CyberChef: "SELECT 'a b' ,\"c d\"" (whitespace inside literals
    // collapsed); hexe copies literals as written.
    assert_eq!(
        text(
            "sql-minify",
            json!({}),
            "SELECT 'a   b'  ,\"c \n d\" , `e  f`"
        ),
        "SELECT 'a   b' ,\"c \n d\" , `e  f`"
    );
    // CyberChef: "SELECT 1 -- note FROM t" (the comment swallows the rest);
    // hexe keeps the comment's line break.
    assert_eq!(
        text(
            "sql-minify",
            json!({}),
            "SELECT 1 -- note\n   FROM t # x\r\n  WHERE 1"
        ),
        "SELECT 1 -- note\nFROM t # x\r\nWHERE 1"
    );
    // An injection payload's trailing comment survives.
    assert_eq!(
        text("sql-minify", json!({}), "' OR 1=1-- -"),
        "' OR 1=1-- -"
    );
    // MySQL executable comments are code: kept.
    assert_eq!(
        text("sql-minify", json!({}), "SELECT /*!50000   UNION */  1"),
        "SELECT /*!50000   UNION */ 1"
    );
    // CyberChef: "f(a) , g (b)" (only the first space before each kind of
    // parenthesis goes); hexe removes all of them.
    assert_eq!(
        text("sql-minify", json!({}), "f (a) , g (b )"),
        "f(a) , g(b)"
    );
}

#[test]
fn sql_minify_passes_other_bytes_through() {
    let out = op("sql-minify", json!({}))
        .apply(b"a\xFF  \xC2b 'x\xFF  y")
        .expect("minifies");
    assert_eq!(out, b"a\xFF \xC2b 'x\xFF  y");
}

#[test]
fn sql_minify_cap_and_cancellation() {
    let minify = op("sql-minify", json!({}));
    let src = "SELECT  a ,  b  FROM  t ".repeat(4000);
    let full = minify.apply(src.as_bytes()).expect("minifies");
    assert_eq!(
        minify.apply_within(src.as_bytes(), full.len()),
        Ok(full.clone())
    );
    assert_eq!(
        minify.apply_within(src.as_bytes(), full.len() - 1),
        Err(OpError::OutputTooLarge {
            limit: full.len() - 1
        })
    );
    assert_eq!(
        cancelled(|cx| minify.run(src.as_bytes(), cx)),
        Err(OpError::Cancelled)
    );
}

/// SQL made of keywords, names, numbers, strings, calls and comments, with
/// random whitespace between tokens (a comma or semicolon written after
/// its token, as sqlformat writes it).
fn sql_text() -> impl Strategy<Value = String> {
    let ws = prop::sample::select(vec![" ", "  ", "\n", "\t", " \r\n "]);
    let token = prop::sample::select(vec![
        "SELECT",
        "a",
        "b1",
        "FROM",
        "t",
        "WHERE",
        "=",
        "1",
        "2.5",
        "AND",
        "OR",
        "'x  y'",
        "\"q r\"",
        "`c  d`",
        "a,",
        "count(*)",
        "f(a, b)",
        "IN (1, 2)",
        "/* c  d */",
        "ORDER BY",
        "LEFT JOIN",
        "ON",
        "CASE WHEN a THEN b ELSE c END",
        "<>",
        "-- note\n",
        "t;",
    ]);
    prop::collection::vec((token, ws), 0..24).prop_map(|parts| {
        parts
            .into_iter()
            .map(|(t, w)| format!("{t}{w}"))
            .collect::<String>()
    })
}

proptest! {
    #[test]
    fn sql_minify_is_stable_under_beautify(src in sql_text()) {
        let minify = op("sql-minify", json!({}));
        let beautify = op("sql-beautify", json!({}));
        let m = minify.apply(src.as_bytes()).expect("minifies");
        prop_assert_eq!(minify.apply(&m).expect("minifies"), m.clone());
        // Only whitespace changes.
        let strip = |v: &[u8]| -> Vec<u8> {
            v.iter().copied().filter(|c| !c.is_ascii_whitespace()).collect()
        };
        prop_assert_eq!(strip(&m), strip(src.as_bytes()));
        // minify ∘ beautify = minify for whitespace-separated tokens (the
        // formatter adds spaces around commas and operators written
        // without them, which minify keeps).
        let b = beautify.apply(src.as_bytes()).expect("formats");
        prop_assert_eq!(minify.apply(&b).expect("minifies"), m.clone());
        prop_assert_eq!(strip(&b), strip(src.as_bytes()));
        // Beautifying the minified query lays it out as the original
        // (sqlformat keeps a line break written before a line comment).
        if !src.contains("--") {
            prop_assert_eq!(beautify.apply(&m).expect("formats"), b);
        }
    }

    #[test]
    fn sql_ops_never_panic_and_respect_the_cap(
        input in any_bytes(),
        indent in prop::collection::vec(any::<u8>(), 0..17),
        limit in 0usize..200,
    ) {
        let hex: String = indent.iter().map(|b| format!("{b:02x}")).collect();
        exercise("sql-beautify", &json!({"indent": {"hex": hex}}), &input, limit)?;
        exercise("sql-minify", &json!({}), &input, limit)?;
    }
}

/// Inputs that drive `sqlformat` towards its worst case, each `n` bytes:
/// short tokens it re-reads the rest of the input at (`a,`, `$$`, `@a`),
/// keywords, strings, comments and nesting up to the depth cap.
pub(super) fn sql_worst_cases(n: usize) -> Vec<(&'static str, Vec<u8>)> {
    let fill = |unit: &[u8]| unit.iter().copied().cycle().take(n).collect::<Vec<u8>>();
    vec![
        ("a,", fill(b"a,")),
        ("$$", fill(b"$$")),
        ("@a", fill(b"@a ")),
        ("?", fill(b"? ")),
        ("select", fill(b"select ")),
        ("case", fill(b"case when a then b end ")),
        ("(a)", fill(b"(a),")),
        ("'x'", fill(b"'x',")),
        ("--", fill(b"--\n")),
        ("/**/", fill(b"/**/")),
        ("a.b", fill(b"a.b ")),
        (":a", fill(b":a ")),
        ("1e1", fill(b"1e1 ")),
    ]
}

/// Times `sql-beautify` on [`sql_worst_cases`] at its input cap against its
/// declared work (one unit is about 50 ns in release; the per-call ceiling
/// is `ops::UNCANCELLABLE_WORK`). Not a check: run it by hand, in release,
/// with `cargo test --release -p hexe-core --lib sql_beautify_timings --
/// --ignored --nocapture`.
#[test]
#[ignore = "a measurement, run by hand"]
fn sql_beautify_timings() {
    let op = (lookup("sql-beautify").expect("registered").build)(&json!({})).expect("builds");
    let n = super::sql_beautify::MAX_INPUT;
    for (name, input) in sql_worst_cases(n) {
        let work = op.cost(input.len()).work;
        let start = std::time::Instant::now();
        let r = op.apply_within(&input, 64 << 20);
        let ns = start.elapsed().as_nanos();
        println!(
            "{name} x {n}: {} ms, {work} units, {} ns/unit, {}",
            ns / 1_000_000,
            ns / u128::from(work.max(1)),
            if r.is_ok() { "ok" } else { "refused" }
        );
    }
}
