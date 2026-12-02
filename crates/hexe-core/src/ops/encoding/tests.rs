//! Known-answer tests for the encoding operations (RFC 4648 §10 vectors
//! where the format has an RFC).

use serde_json::{json, Value};

use crate::ops::lookup;

fn run(id: &str, args: Value, input: &[u8]) -> Vec<u8> {
    let spec = lookup(id).expect("registered");
    (spec.build)(&args)
        .expect("arguments build")
        .apply(input)
        .expect("applies")
}

fn text(id: &str, args: Value, input: &str) -> String {
    String::from_utf8(run(id, args, input.as_bytes())).expect("text out")
}

#[test]
fn base64_rfc4648_vectors() {
    for (plain, encoded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(text("base64-encode", json!({}), plain), encoded);
        assert_eq!(text("base64-decode", json!({}), encoded), plain);
    }
}

#[test]
fn base32_rfc4648_vectors() {
    for (plain, encoded) in [
        ("", ""),
        ("f", "MY======"),
        ("fo", "MZXQ===="),
        ("foo", "MZXW6==="),
        ("foob", "MZXW6YQ="),
        ("fooba", "MZXW6YTB"),
        ("foobar", "MZXW6YTBOI======"),
    ] {
        assert_eq!(text("base32-encode", json!({}), plain), encoded);
        assert_eq!(text("base32-decode", json!({}), encoded), plain);
    }
}

#[test]
fn hex_rfc4648_base16_vector() {
    // RFC 4648 §10 writes Base16 in upper case; hexe emits lower case and
    // reads both.
    assert_eq!(text("hex-encode", json!({}), "foobar"), "666f6f626172");
    assert_eq!(text("hex-decode", json!({}), "666F6F626172"), "foobar");
    assert_eq!(text("hex-decode", json!({}), "666f6f626172"), "foobar");
}

#[test]
fn url_known_answers() {
    // RFC 3986 §2.1: a space is %20, `&` is %26, upper-case hex digits.
    assert_eq!(
        text("url-encode", json!({"mode": "non_unreserved"}), "a b&c~"),
        "a%20b%26c~"
    );
    assert_eq!(
        text("url-encode", json!({"mode": "all_chars"}), "a b"),
        "%61%20%62"
    );
    assert_eq!(text("url-decode", json!({}), "a%20b%26c"), "a b&c");
    assert_eq!(text("url-decode", json!({"form": true}), "a+b"), "a b");
}

#[test]
fn html_known_answers() {
    assert_eq!(text("html-encode", json!({}), "<a>&"), "&lt;a&gt;&amp;");
    assert_eq!(
        text("html-decode", json!({}), "&lt;&amp;&#x41;&#65;"),
        "<&AA"
    );
}

#[test]
fn unicode_escape_known_answers() {
    assert_eq!(text("unicode-unescape", json!({}), "caf\\u00e9"), "café");
    let escaped = text("unicode-escape", json!({}), "café");
    assert_eq!(escaped.to_lowercase(), "caf\\u00e9");
    assert_eq!(text("unicode-unescape", json!({}), &escaped), "café");
}

// ===========================================================================
// Tier-1 data-format operations (TX-T3)
// ===========================================================================

use std::sync::atomic::AtomicBool;

use proptest::prelude::*;

use crate::ops::{ArgsError, Cost, OpCx, OpError, Operation};
use crate::transmuter::Transform;

fn built(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).expect("arguments build")
}

fn try_run(id: &str, args: Value, input: &[u8]) -> Result<Vec<u8>, OpError> {
    built(id, args).apply(input)
}

/// The error text of a run that must fail.
fn fail(id: &str, args: Value, input: &[u8]) -> String {
    try_run(id, args, input).expect_err("must fail").to_string()
}

/// The refusal of arguments that must not build.
fn refused(id: &str, args: Value) -> ArgsError {
    match (lookup(id).expect("registered").build)(&args) {
        Ok(_) => panic!("{id} must not build from {args}"),
        Err(e) => e,
    }
}

fn unhex(text: &str) -> Vec<u8> {
    run("hex-decode", json!({}), text.as_bytes())
}

// ---- CyberChef's own pairs --------------------------------------------------

#[test]
fn cyberchef_data_format_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/encoding.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 60);
    let mut differences = 0;
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let bytes = |key: &str| -> Option<Vec<u8>> {
            if let Some(text) = case.get(key) {
                return Some(text.as_str().expect("text").as_bytes().to_vec());
            }
            case.get(format!("{key}_hex").as_str())
                .map(|hex| unhex(hex.as_str().expect("hex text")))
        };
        if case.get("cyberchef").is_some() {
            // A deliberate difference: hexe's answer, upstream's, and why.
            assert!(case.get("why").is_some(), "{name}: say why");
            differences += 1;
        }
        let mut data = bytes("input").expect("input");
        let mut failed = false;
        for step in case["steps"].as_array().expect("steps") {
            let mut args = step.as_table().expect("a table").clone();
            let op = args.remove("op").expect("op");
            let spec = lookup(op.as_str().expect("id")).expect("registered");
            let args = serde_json::to_value(&args).expect("JSON arguments");
            let built = match (spec.build)(&args) {
                Ok(built) => built,
                Err(e) => {
                    assert_eq!(
                        Some(e.to_string().as_str()),
                        case.get("build_error").and_then(|v| v.as_str()),
                        "{name}"
                    );
                    failed = true;
                    break;
                }
            };
            match built.apply(&data) {
                Ok(out) => data = out,
                Err(e) => {
                    assert_eq!(
                        Some(e.to_string().as_str()),
                        case.get("error").and_then(|v| v.as_str()),
                        "{name}"
                    );
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            continue;
        }
        assert!(
            case.get("error").is_none() && case.get("build_error").is_none(),
            "{name}: should have failed"
        );
        let expected = bytes("expected").expect("expected");
        assert_eq!(
            String::from_utf8_lossy(&data),
            String::from_utf8_lossy(&expected),
            "{name}"
        );
        assert_eq!(data, expected, "{name}");
    }
    // Hexdump's ASCII column (two cases), the Base85 error wording and the
    // width refused at build.
    assert_eq!(differences, 4);
}

// ---- Base58 ------------------------------------------------------------------

#[test]
fn base58_bitcoin_vectors() {
    // draft-msporny-base58-03 §5 "Test Vectors", Bitcoin alphabet; all three
    // checked against https://www.ietf.org/archive/id/draft-msporny-base58-03.txt
    // (2026-11-30).
    for (plain, encoded) in [
        (b"Hello World!".to_vec(), "2NEpo7TZRRrLZSi2U"),
        (
            b"The quick brown fox jumps over the lazy dog.".to_vec(),
            "USm3fpXnKG5EUBx2ndxBDMPVciP5hGey2Jh4NDv6gmeo1LkMeiKrLJUUBk6Z",
        ),
        (unhex("0000287fb4cd"), "11233QC4"),
    ] {
        assert_eq!(run("base58-encode", json!({}), &plain), encoded.as_bytes());
        assert_eq!(run("base58-decode", json!({}), encoded.as_bytes()), plain);
    }
}

#[test]
fn base58_alphabets_and_leniency() {
    // The Flickr alphabet has the lower-case letters first (the alphabet is
    // the bs58 crate's; pinned here, and it reads back).
    assert_eq!(
        text(
            "base58-encode",
            json!({"alphabet": "flickr"}),
            "Hello World!"
        ),
        "2nePN7syqqRkyrH2t"
    );
    assert_eq!(
        text(
            "base58-decode",
            json!({"alphabet": "flickr"}),
            "2nePN7syqqRkyrH2t"
        ),
        "Hello World!"
    );
    // A custom alphabet written with ranges is the same alphabet.
    let bitcoin = json!({"custom_alphabet": "1-9A-HJ-NP-Za-km-z"});
    assert_eq!(
        text("base58-encode", bitcoin.clone(), "Hello World!"),
        "2NEpo7TZRRrLZSi2U"
    );
    assert_eq!(
        text("base58-decode", bitcoin, "2NEpo7TZRRrLZSi2U"),
        "Hello World!"
    );
    // CyberChef's default: bytes outside the alphabet are skipped (0, O, I
    // and l are not Base58 characters).
    assert_eq!(
        run("base58-decode", json!({}), b"2NEpo7TZ\nRRrLZ Si2U\xFF0OIl"),
        b"Hello World!"
    );
    assert_eq!(
        fail(
            "base58-decode",
            json!({"remove_non_alphabet": false}),
            b"2NEpo0"
        ),
        "not a character of the Base58 alphabet at byte 5"
    );
    for bad in ["abc", "1-9A-HJ-NP-Za-km-zz", "1-9A-HJ-NP-Za-km-y\u{e9}"] {
        let e = refused("base58-encode", json!({ "custom_alphabet": bad }));
        assert_eq!(e.key(), Some("custom_alphabet"), "{bad}: {e}");
        let e = refused("base58-decode", json!({ "custom_alphabet": bad }));
        assert_eq!(e.key(), Some("custom_alphabet"), "{bad}: {e}");
    }
}

#[test]
fn base58_input_cap_and_quadratic_cost() {
    let max = super::base58::MAX_INPUT;
    for id in ["base58-encode", "base58-decode"] {
        let op = built(id, json!({}));
        // At the cap it works, one byte over it is refused.
        assert!(op.apply(&vec![b'2'; max]).is_ok(), "{id}");
        assert_eq!(
            op.apply(&vec![b'2'; max + 1]),
            Err(OpError::Refused("Base58 input is over 16 KiB".into())),
            "{id}"
        );
        // The declared cost grows with the square of the input.
        assert_eq!(op.cost(0), Cost::linear(0), "{id}");
        assert_eq!(op.cost(6400).work, 6400 * 6400 / 64 + 101, "{id}");
        assert!(op.cost(max).work > 100 * op.cost(max / 16).work, "{id}");
    }
    // Skipped bytes do not count against the cap.
    let mut spaced = vec![b' '; max];
    spaced.extend(vec![b'2'; 8]);
    assert!(try_run("base58-decode", json!({}), &spaced).is_ok());
}

// ---- Base85 ------------------------------------------------------------------

#[test]
fn base85_z85_rfc32_vector() {
    // ZeroMQ RFC 32 (Z85), "Test Case": 86 4F D2 6F B5 59 F7 5B ↔ HelloWorld
    // (checked against https://rfc.zeromq.org/spec/32/, 2026-11-30).
    let bytes = unhex("864FD26FB559F75B");
    let z85 = json!({"alphabet": "z85"});
    assert_eq!(run("base85-encode", z85.clone(), &bytes), b"HelloWorld");
    assert_eq!(run("base85-decode", z85, b"HelloWorld"), bytes);
    // The RFC 1924 character set has the same digits in another order
    // (0-9, A-Z, a-z, then punctuation): the letters swap case.
    let ipv6 = json!({"alphabet": "ipv6"});
    assert_eq!(run("base85-encode", ipv6.clone(), &bytes), b"hELLOwORLD");
    assert_eq!(run("base85-decode", ipv6, b"hELLOwORLD"), bytes);
    // RFC 1924 §5's example address is written in that set only (checked
    // against https://www.ietf.org/rfc/rfc1924.txt, 2026-11-30).
    let strict = json!({"alphabet": "ipv6", "remove_non_alphabet": false});
    assert_eq!(
        try_run("base85-decode", strict, b"4)+k&C#VzJ4br>0wv%Yp").map(|b| b.len()),
        Ok(16)
    );
}

#[test]
fn base85_ascii85_groups_and_delimiters() {
    // Adobe's Ascii85: PostScript Language Reference, 3rd ed., §3.13.3
    // "ASCII85Encode Filter" (pp. 131-132,
    // https://www.adobe.com/jp/print/postscript/pdfs/PLRM.pdf) gives the
    // rules: a full zero group is z, a final n bytes are written as n + 1
    // characters without the z case. It has no worked vectors; "Man " is
    // 9jqo^ and FFFFFFFF is s8W-! from https://en.wikipedia.org/wiki/Ascii85
    // ("Example for Ascii85" and "Encoding"), and every value below was
    // recomputed from the PLRM formula (checked 2026-11-30).
    assert_eq!(text("base85-encode", json!({}), "Man "), "9jqo^");
    assert_eq!(text("base85-encode", json!({}), "Man"), "9jqo");
    assert_eq!(run("base85-encode", json!({}), &[0; 4]), b"z");
    assert_eq!(run("base85-encode", json!({}), &[0xFF; 4]), b"s8W-!");
    assert_eq!(
        text("base85-encode", json!({"include_delimiter": true}), "Man "),
        "<~9jqo^~>"
    );
    assert_eq!(
        text("base85-encode", json!({"include_delimiter": true}), ""),
        ""
    );
    // Only a FULL zero group is z: a short one keeps its length. CyberChef
    // writes z here too, which decodes to four bytes instead of one.
    assert_eq!(run("base85-encode", json!({}), &[0]), b"!!");
    assert_eq!(run("base85-decode", json!({}), b"!!"), [0]);
    // z is Ascii85's: the other alphabets write zeros as digits.
    assert_eq!(
        run("base85-encode", json!({"alphabet": "z85"}), &[0; 4]),
        b"00000"
    );
    // Decoding drops the delimiters, whitespace and line breaks.
    assert_eq!(text("base85-decode", json!({}), "<~9jqo^~>"), "Man ");
    assert_eq!(text("base85-decode", json!({}), " <~9j\nqo^~>\n"), "Man ");
    assert_eq!(run("base85-decode", json!({}), b"z9jqo"), b"\0\0\0\0Man");
}

#[test]
fn base85_decoder_edges() {
    // A lone last character holds no byte (as in CyberChef).
    assert_eq!(text("base85-decode", json!({}), "9jqo^9"), "Man ");
    // A group over 2^32 wraps (as in CyberChef): s8W-! is FFFFFFFF, the
    // next value is 0.
    assert_eq!(run("base85-decode", json!({}), b"s8W-!"), [0xFF; 4]);
    assert_eq!(run("base85-decode", json!({}), b"s8W-\""), [0; 4]);
    // Strict: the offset of the first byte outside the alphabet.
    let strict = json!({"remove_non_alphabet": false});
    assert_eq!(
        fail("base85-decode", strict.clone(), b"9jqo^ 9jqo^"),
        "not a character of the Base85 alphabet at byte 5"
    );
    // The zero-group character inside a group is refused (CyberChef
    // computes with it as digit -1).
    assert_eq!(
        fail("base85-decode", strict, b"9jzo^"),
        "not a character of the Base85 alphabet at byte 2"
    );
    // No zero-group character at all: z is then skipped like any other
    // byte outside the alphabet.
    let none = json!({"zero_group": ""});
    assert_eq!(text("base85-decode", none, "z9jqo^"), "Man ");
    // With Z85 the default z is a digit, not four zero bytes (CyberChef
    // refuses that combination; hexe lets the alphabet win).
    assert_eq!(
        run("base85-decode", json!({"alphabet": "z85"}), b"zzzzz").len(),
        4
    );
    for id in ["base85-encode", "base85-decode"] {
        let e = refused(id, json!({"custom_alphabet": "!-t"}));
        assert_eq!(e.key(), Some("custom_alphabet"), "{id}");
        assert_eq!(
            e.to_string(),
            "custom_alphabet: the alphabet must have exactly 85 characters"
        );
    }
    // A custom alphabet equal to the standard one is the standard one.
    assert_eq!(
        run("base85-encode", json!({"custom_alphabet": "!-u"}), &[0; 4]),
        b"z"
    );
}

// ---- Charcode, decimal, binary, octal -----------------------------------------

#[test]
fn charcode_known_answers() {
    // The Unicode code charts: A is U+0041, € U+20AC, 😀 U+1F600; hex codes
    // are padded to 2, 4 and 6 digits.
    assert_eq!(
        text("charcode-encode", json!({}), "A\u{20ac}\u{1F600}"),
        "41 20ac 01f600"
    );
    assert_eq!(
        text("charcode-decode", json!({}), "41 20ac 01f600"),
        "A\u{20ac}\u{1F600}"
    );
    // CyberChef's own example (the description of To Charcode).
    let greek = "\u{393}\u{3b5}\u{3b9}\u{3ac} \u{3c3}\u{3bf}\u{3c5}";
    let codes = "0393 03b5 03b9 03ac 20 03c3 03bf 03c5";
    assert_eq!(text("charcode-encode", json!({}), greek), codes);
    assert_eq!(text("charcode-decode", json!({}), codes), greek);
    // Other bases are not padded.
    let decimal = json!({"base": 10, "delimiter": ","});
    assert_eq!(
        text("charcode-encode", decimal.clone(), "A\u{20ac}"),
        "65,8364"
    );
    assert_eq!(text("charcode-decode", decimal, "65,8364"), "A\u{20ac}");
    assert_eq!(text("charcode-encode", json!({"base": 2}), "A"), "1000001");
    assert_eq!(text("charcode-encode", json!({"base": 36}), "z{"), "3e 3f");
    assert_eq!(text("charcode-encode", json!({}), ""), "");
    assert_eq!(text("charcode-decode", json!({}), ""), "");
}

#[test]
fn charcode_decoder_rules() {
    // Always UTF-8 out: CyberChef writes the single byte E9 when every code
    // is below 256; hexe's output does not depend on the other codes.
    assert_eq!(text("charcode-decode", json!({}), "e9"), "\u{e9}");
    // Empty pieces (a doubled or trailing delimiter, a line break) are
    // skipped.
    assert_eq!(text("charcode-decode", json!({}), "41  42 \n"), "AB");
    // One undelimited hex run over 17 characters: two digits each (as
    // CyberChef does).
    assert_eq!(
        text("charcode-decode", json!({}), "414243444546474849"),
        "ABCDEFGHI"
    );
    // In another base a single code can be that long, so the rule is
    // base 16 only (CyberChef applies it in every base).
    assert_eq!(
        text(
            "charcode-decode",
            json!({"base": 2}),
            "000000000000001000001"
        ),
        "A"
    );
    assert_eq!(
        fail("charcode-decode", json!({}), b"41 4g"),
        "not a base-16 number at byte 3"
    );
    assert_eq!(
        fail("charcode-decode", json!({}), b"41 +42"),
        "not a base-16 number at byte 3"
    );
    // Surrogates and values past U+10FFFF are not characters.
    assert_eq!(
        fail("charcode-decode", json!({}), b"41 d800"),
        "not a Unicode code point at byte 3"
    );
    assert_eq!(
        fail("charcode-decode", json!({}), b"110000"),
        "not a Unicode code point at byte 0"
    );
    // The encoder needs text.
    assert_eq!(
        try_run("charcode-encode", json!({}), b"ab\xFFc"),
        Err(OpError::NotUtf8 { offset: 2 })
    );
    let e = refused("charcode-decode", json!({"delimiter": ""}));
    assert_eq!(e.to_string(), "delimiter: the delimiter is empty");
    assert_eq!(
        refused("charcode-encode", json!({"base": 37})).key(),
        Some("base")
    );
}

#[test]
fn decimal_known_answers() {
    // RFC 20 (ASCII): H e l l o are 72 101 108 108 111.
    assert_eq!(
        text("decimal-encode", json!({}), "Hello"),
        "72 101 108 108 111"
    );
    assert_eq!(
        text("decimal-decode", json!({}), "72 101 108 108 111"),
        "Hello"
    );
    // Signed is two's complement: 0xFF is -1, 0x80 is -128.
    let signed = json!({"signed": true, "delimiter": ","});
    assert_eq!(
        run("decimal-encode", signed.clone(), &[0, 127, 128, 255]),
        b"0,127,-128,-1"
    );
    assert_eq!(
        run("decimal-decode", signed, b"0,127,-128,-1"),
        [0, 127, 128, 255]
    );
    assert_eq!(text("decimal-encode", json!({}), ""), "");
    assert_eq!(text("decimal-decode", json!({}), " \n"), "");
    // Leading zeros and surrounding whitespace are fine.
    assert_eq!(text("decimal-decode", json!({}), "072  0101\n"), "He");
}

#[test]
fn decimal_decoder_is_strict_about_values() {
    // CyberChef wraps every value to a byte and reads garbage as 0; hexe
    // names the offset.
    assert_eq!(
        fail("decimal-decode", json!({}), b"72 256"),
        "over 255 at byte 3"
    );
    assert_eq!(
        fail("decimal-decode", json!({}), b"72 -1"),
        "a negative number needs signed values at byte 3"
    );
    assert_eq!(
        fail("decimal-decode", json!({}), b"72 1o1"),
        "not a decimal number at byte 3"
    );
    assert_eq!(
        fail("decimal-decode", json!({"signed": true}), b"1 -"),
        "not a decimal number at byte 2"
    );
    // With signed values any whole number wraps, however long.
    assert_eq!(
        run(
            "decimal-decode",
            json!({"signed": true}),
            b"256 -257 100000000000000000000000000000001"
        ),
        [0, 255, 1]
    );
    // The auto delimiter splits on anything but digits and minus signs.
    assert_eq!(
        run(
            "decimal-decode",
            json!({"auto": true}),
            b"72, 101;108\t108\xC3\xA9111"
        ),
        b"Hello"
    );
    let e = refused("decimal-decode", json!({"delimiter": ""}));
    assert_eq!(e.key(), Some("delimiter"));
    // The auto delimiter needs none.
    assert_eq!(
        text(
            "decimal-decode",
            json!({"delimiter": "", "auto": true}),
            "72 105"
        ),
        "Hi"
    );
}

#[test]
fn binary_known_answers() {
    // RFC 20 (ASCII): H is 100 1000, i is 110 1001.
    assert_eq!(text("binary-encode", json!({}), "Hi"), "01001000 01101001");
    assert_eq!(text("binary-decode", json!({}), "01001000 01101001"), "Hi");
    assert_eq!(
        text("binary-encode", json!({"delimiter": ""}), "Hi"),
        "0100100001101001"
    );
    assert_eq!(
        text(
            "binary-decode",
            json!({"delimiter": ""}),
            "0100100001101001"
        ),
        "Hi"
    );
    // The byte length is a minimum width when encoding …
    assert_eq!(
        run("binary-encode", json!({"byte_length": 4}), &[1, 255]),
        b"0001 11111111"
    );
    assert_eq!(
        run("binary-encode", json!({"byte_length": 10}), &[1]),
        b"0000000001"
    );
    // … and the group size when decoding; of a longer group the low eight
    // bits are kept, and a short last group is read as it is.
    assert_eq!(
        run("binary-decode", json!({"byte_length": 4}), b"0001 1111 11"),
        [1, 15, 3]
    );
    assert_eq!(
        run("binary-decode", json!({"byte_length": 10}), b"1101001000"),
        [0x48]
    );
    // Whitespace is skipped whatever the delimiter is.
    assert_eq!(
        text(
            "binary-decode",
            json!({"delimiter": ","}),
            "01001000,\n01101001\n"
        ),
        "Hi"
    );
    assert_eq!(
        fail("binary-decode", json!({}), b"0100 2000"),
        "not a binary digit at byte 5"
    );
    assert_eq!(
        fail("binary-decode", json!({}), b"01\xFF"),
        "not a binary digit at byte 2"
    );
}

#[test]
fn octal_known_answers() {
    // RFC 20 (ASCII) gives the codes in octal columns: K is 113, space 40.
    assert_eq!(text("octal-encode", json!({}), "K n"), "113 40 156");
    assert_eq!(text("octal-decode", json!({}), "113 40 156"), "K n");
    assert_eq!(
        run("octal-encode", json!({}), &[0, 7, 8, 255]),
        b"0 7 10 377"
    );
    assert_eq!(
        run("octal-decode", json!({}), b"0 7 10 377"),
        [0, 7, 8, 255]
    );
    // CyberChef's own example (the description of To Octal).
    let greek = "\u{393}\u{3b5}\u{3b9}\u{3ac} \u{3c3}\u{3bf}\u{3c5}";
    let octal = "316 223 316 265 316 271 316 254 40 317 203 316 277 317 205";
    assert_eq!(text("octal-encode", json!({}), greek), octal);
    assert_eq!(text("octal-decode", json!({}), octal), greek);
    assert_eq!(
        text("octal-decode", json!({"delimiter": ","}), "0113,,040\n"),
        "K "
    );
    // CyberChef wraps a value over 377 to a byte and reads garbage as 0.
    assert_eq!(
        fail("octal-decode", json!({}), b"113 400"),
        "over 377 at byte 4"
    );
    assert_eq!(
        fail("octal-decode", json!({}), b"113 48"),
        "not an octal number at byte 4"
    );
    assert_eq!(
        refused("octal-decode", json!({"delimiter": ""})).key(),
        Some("delimiter")
    );
}

// ---- Quoted-printable ---------------------------------------------------------

#[test]
fn quoted_printable_rfc2045_examples() {
    // RFC 2045 §6.7 rule 1: form feed (12) is =0C and the equals sign (61)
    // is =3D.
    assert_eq!(
        run("quoted-printable-encode", json!({}), b"a\x0c=b"),
        b"a=0C=3Db"
    );
    assert_eq!(
        run("quoted-printable-decode", json!({}), b"a=0C=3Db"),
        b"a\x0c=b"
    );
    // RFC 2045 §6.7 rule 5: the soft line break example.
    let wrapped = "Now's the time =\r\nfor all folk to come=\r\n to the aid of their country.";
    assert_eq!(
        text("quoted-printable-decode", json!({}), wrapped),
        "Now's the time for all folk to come to the aid of their country."
    );
    // Rule 3: white space at the end of a line is encoded; rule 4: a CRLF
    // is a line break in text and =0D=0A in binary.
    assert_eq!(
        text("quoted-printable-encode", json!({}), "a \r\nb\t"),
        "a=20\r\nb=09"
    );
    assert_eq!(
        text(
            "quoted-printable-encode",
            json!({"line_breaks": "binary"}),
            "a\r\nb"
        ),
        "a=0D=0Ab"
    );
    // UTF-8 goes byte by byte, and so does anything else.
    assert_eq!(
        text("quoted-printable-encode", json!({}), "caf\u{e9}"),
        "caf=C3=A9"
    );
    assert_eq!(
        run("quoted-printable-encode", json!({}), b"\xFF\x00"),
        b"=FF=00"
    );
}

#[test]
fn quoted_printable_lines_and_strictness() {
    // Rule 5: no encoded line is longer than 76 characters.
    let long = "x".repeat(200);
    let encoded = text("quoted-printable-encode", json!({}), &long);
    assert!(encoded.split("\r\n").all(|line| line.len() <= 76));
    assert_eq!(encoded.matches("=\r\n").count(), 2);
    assert_eq!(text("quoted-printable-decode", json!({}), &encoded), long);
    // hexe follows RFC 2045 where CyberChef's encoder (mimelib) differs:
    // `"`, `?` and `_` stay literal (CyberChef writes =22, =3F, =5F) and a
    // lone LF is encoded (CyberChef rewrites it to CRLF).
    assert_eq!(
        text("quoted-printable-encode", json!({}), "\"a?b_c\"\n"),
        "\"a?b_c\"=0A"
    );
    // Lenient by default, as CyberChef is: a malformed escape stays and a
    // lower-case one is read.
    assert_eq!(
        text("quoted-printable-decode", json!({}), "a=ZZb=4"),
        "a=ZZb=4"
    );
    assert_eq!(run("quoted-printable-decode", json!({}), b"=e9"), [0xE9]);
    // Unlike CyberChef, raw bytes that are not printable ASCII are dropped
    // and line breaks come out as CRLF (the crate's reading of the RFC).
    assert_eq!(
        run("quoted-printable-decode", json!({}), b"a\xFFb \nc"),
        b"ab\r\nc"
    );
    let strict = json!({"strict": true});
    assert_eq!(
        fail("quoted-printable-decode", strict.clone(), b"a=ZZb"),
        "invalid quoted-printable (A '=' followed by non-hex characters was found in the input) at byte 0"
    );
    assert!(try_run("quoted-printable-decode", strict.clone(), b"=e9").is_err());
    assert!(try_run("quoted-printable-decode", strict, b"caf\xC3\xA9").is_err());
    // The cap: the output is never shorter than the input.
    let op = built("quoted-printable-encode", json!({}));
    assert_eq!(op.apply_within(b"abcd", 4), Ok(b"abcd".to_vec()));
    assert_eq!(
        op.apply_within(b"abcde", 4),
        Err(OpError::OutputTooLarge { limit: 4 })
    );
    assert_eq!(
        op.apply_within(b"ab=d", 4),
        Err(OpError::OutputTooLarge { limit: 4 })
    );
}

// ---- Punycode -----------------------------------------------------------------

/// RFC 3492 §7.1 "Sample strings": (name, code points, Punycode).
const RFC3492_SAMPLES: &[(&str, &[u32], &str)] = &[
    (
        "A Arabic (Egyptian)",
        &[
            0x0644, 0x064A, 0x0647, 0x0645, 0x0627, 0x0628, 0x062A, 0x0643, 0x0644, 0x0645, 0x0648,
            0x0634, 0x0639, 0x0631, 0x0628, 0x064A, 0x061F,
        ],
        "egbpdaj6bu4bxfgehfvwxn",
    ),
    (
        "B Chinese (simplified)",
        &[
            0x4ED6, 0x4EEC, 0x4E3A, 0x4EC0, 0x4E48, 0x4E0D, 0x8BF4, 0x4E2D, 0x6587,
        ],
        "ihqwcrb4cv8a8dqg056pqjye",
    ),
    (
        "C Chinese (traditional)",
        &[
            0x4ED6, 0x5011, 0x7232, 0x4EC0, 0x9EBD, 0x4E0D, 0x8AAA, 0x4E2D, 0x6587,
        ],
        "ihqwctvzc91f659drss3x8bo0yb",
    ),
    (
        "D Czech",
        &[
            0x0050, 0x0072, 0x006F, 0x010D, 0x0070, 0x0072, 0x006F, 0x0073, 0x0074, 0x011B, 0x006E,
            0x0065, 0x006D, 0x006C, 0x0075, 0x0076, 0x00ED, 0x010D, 0x0065, 0x0073, 0x006B, 0x0079,
        ],
        "Proprostnemluvesky-uyb24dma41a",
    ),
    (
        "E Hebrew",
        &[
            0x05DC, 0x05DE, 0x05D4, 0x05D4, 0x05DD, 0x05E4, 0x05E9, 0x05D5, 0x05D8, 0x05DC, 0x05D0,
            0x05DE, 0x05D3, 0x05D1, 0x05E8, 0x05D9, 0x05DD, 0x05E2, 0x05D1, 0x05E8, 0x05D9, 0x05EA,
        ],
        "4dbcagdahymbxekheh6e0a7fei0b",
    ),
    (
        "F Hindi (Devanagari)",
        &[
            0x092F, 0x0939, 0x0932, 0x094B, 0x0917, 0x0939, 0x093F, 0x0928, 0x094D, 0x0926, 0x0940,
            0x0915, 0x094D, 0x092F, 0x094B, 0x0902, 0x0928, 0x0939, 0x0940, 0x0902, 0x092C, 0x094B,
            0x0932, 0x0938, 0x0915, 0x0924, 0x0947, 0x0939, 0x0948, 0x0902,
        ],
        "i1baa7eci9glrd9b2ae1bj0hfcgg6iyaf8o0a1dig0cd",
    ),
    (
        "G Japanese (kanji and hiragana)",
        &[
            0x306A, 0x305C, 0x307F, 0x3093, 0x306A, 0x65E5, 0x672C, 0x8A9E, 0x3092, 0x8A71, 0x3057,
            0x3066, 0x304F, 0x308C, 0x306A, 0x3044, 0x306E, 0x304B,
        ],
        "n8jok5ay5dzabd5bym9f0cm5685rrjetr6pdxa",
    ),
    (
        "H Korean (Hangul syllables)",
        &[
            0xC138, 0xACC4, 0xC758, 0xBAA8, 0xB4E0, 0xC0AC, 0xB78C, 0xB4E4, 0xC774, 0xD55C, 0xAD6D,
            0xC5B4, 0xB97C, 0xC774, 0xD574, 0xD55C, 0xB2E4, 0xBA74, 0xC5BC, 0xB9C8, 0xB098, 0xC88B,
            0xC744, 0xAE4C,
        ],
        "989aomsvi5e83db1d2a355cv1e0vak1dwrv93d5xbh15a0dt30a5jpsd879ccm6fea98c",
    ),
    (
        // The RFC writes one digit of this sample in upper case (a case
        // annotation, RFC 3492 appendix A); it decodes the same.
        "I Russian (Cyrillic)",
        &[
            0x043F, 0x043E, 0x0447, 0x0435, 0x043C, 0x0443, 0x0436, 0x0435, 0x043E, 0x043D, 0x0438,
            0x043D, 0x0435, 0x0433, 0x043E, 0x0432, 0x043E, 0x0440, 0x044F, 0x0442, 0x043F, 0x043E,
            0x0440, 0x0443, 0x0441, 0x0441, 0x043A, 0x0438,
        ],
        "b1abfaaepdrnnbgefbaDotcwatmq2g4l",
    ),
    (
        "J Spanish",
        &[
            0x0050, 0x006F, 0x0072, 0x0071, 0x0075, 0x00E9, 0x006E, 0x006F, 0x0070, 0x0075, 0x0065,
            0x0064, 0x0065, 0x006E, 0x0073, 0x0069, 0x006D, 0x0070, 0x006C, 0x0065, 0x006D, 0x0065,
            0x006E, 0x0074, 0x0065, 0x0068, 0x0061, 0x0062, 0x006C, 0x0061, 0x0072, 0x0065, 0x006E,
            0x0045, 0x0073, 0x0070, 0x0061, 0x00F1, 0x006F, 0x006C,
        ],
        "PorqunopuedensimplementehablarenEspaol-fmd56a",
    ),
    (
        "K Vietnamese",
        &[
            0x0054, 0x1EA1, 0x0069, 0x0073, 0x0061, 0x006F, 0x0068, 0x1ECD, 0x006B, 0x0068, 0x00F4,
            0x006E, 0x0067, 0x0074, 0x0068, 0x1EC3, 0x0063, 0x0068, 0x1EC9, 0x006E, 0x00F3, 0x0069,
            0x0074, 0x0069, 0x1EBF, 0x006E, 0x0067, 0x0056, 0x0069, 0x1EC7, 0x0074,
        ],
        "TisaohkhngthchnitingVit-kjcr8268qyxafd2f1b9g",
    ),
    (
        "L 3<nen>B<gumi><kinpachi><sensei>",
        &[
            0x0033, 0x5E74, 0x0042, 0x7D44, 0x91D1, 0x516B, 0x5148, 0x751F,
        ],
        "3B-ww4c5e180e575a65lsy2b",
    ),
    (
        "M <amuro><namie>-with-SUPER-MONKEYS",
        &[
            0x5B89, 0x5BA4, 0x5948, 0x7F8E, 0x6075, 0x002D, 0x0077, 0x0069, 0x0074, 0x0068, 0x002D,
            0x0053, 0x0055, 0x0050, 0x0045, 0x0052, 0x002D, 0x004D, 0x004F, 0x004E, 0x004B, 0x0045,
            0x0059, 0x0053,
        ],
        "-with-SUPER-MONKEYS-pc58ag80a8qai00g7n9n",
    ),
    (
        "N Hello-Another-Way-<sorezore><no><basho>",
        &[
            0x0048, 0x0065, 0x006C, 0x006C, 0x006F, 0x002D, 0x0041, 0x006E, 0x006F, 0x0074, 0x0068,
            0x0065, 0x0072, 0x002D, 0x0057, 0x0061, 0x0079, 0x002D, 0x305D, 0x308C, 0x305E, 0x308C,
            0x306E, 0x5834, 0x6240,
        ],
        "Hello-Another-Way--fc4qua05auwb3674vfr0b",
    ),
    (
        "O <hitotsu><yane><no><shita>2",
        &[
            0x3072, 0x3068, 0x3064, 0x5C4B, 0x6839, 0x306E, 0x4E0B, 0x0032,
        ],
        "2-u9tlzr9756bt3uc0v",
    ),
    (
        "P Maji<de>Koi<suru>5<byou><mae>",
        &[
            0x004D, 0x0061, 0x006A, 0x0069, 0x3067, 0x004B, 0x006F, 0x0069, 0x3059, 0x308B, 0x0035,
            0x79D2, 0x524D,
        ],
        "MajiKoi5-783gue6qz075azm5e",
    ),
    (
        "Q <pafii>de<runba>",
        &[
            0x30D1, 0x30D5, 0x30A3, 0x30FC, 0x0064, 0x0065, 0x30EB, 0x30F3, 0x30D0,
        ],
        "de-jg4avhby1noc0d",
    ),
    (
        "R <sono><supiido><de>",
        &[0x305D, 0x306E, 0x30B9, 0x30D4, 0x30FC, 0x30C9, 0x3067],
        "d9juau41awczczp",
    ),
    (
        "S -> $1.00 <-",
        &[
            0x002D, 0x003E, 0x0020, 0x0024, 0x0031, 0x002E, 0x0030, 0x0030, 0x0020, 0x003C, 0x002D,
        ],
        "-> $1.00 <--",
    ),
];

#[test]
fn punycode_rfc3492_sample_strings() {
    assert_eq!(RFC3492_SAMPLES.len(), 19);
    for (name, points, encoded) in RFC3492_SAMPLES {
        let plain: String = points
            .iter()
            .map(|&p| char::from_u32(p).expect("a character"))
            .collect();
        // An encoder writes lower-case digits; the basic characters keep
        // their case, so only sample I differs from the RFC's spelling.
        let ours = text("punycode-encode", json!({}), &plain);
        if name.starts_with('I') {
            assert_eq!(ours, encoded.to_lowercase(), "{name}");
        } else {
            assert_eq!(ours, *encoded, "{name}");
        }
        assert_eq!(text("punycode-decode", json!({}), encoded), plain, "{name}");
        assert_eq!(text("punycode-decode", json!({}), &ours), plain, "{name}");
    }
}

#[test]
fn punycode_domain_names() {
    let idn = json!({"idn": true});
    // RFC 3492 §7.1 sample L as a label with the ACE prefix of RFC 3490 §5.
    let l = "3\u{5E74}B\u{7D44}\u{91D1}\u{516B}\u{5148}\u{751F}";
    assert_eq!(
        text("punycode-encode", idn.clone(), &format!("www.{l}.example")),
        "www.xn--3B-ww4c5e180e575a65lsy2b.example"
    );
    assert_eq!(
        text(
            "punycode-decode",
            idn.clone(),
            "www.xn--3B-ww4c5e180e575a65lsy2b.example"
        ),
        format!("www.{l}.example")
    );
    // Word by word; the part before an @ and ASCII labels are kept, the
    // ideographic full stop (RFC 3490 §3.1) is a dot.
    assert_eq!(
        text(
            "punycode-encode",
            idn.clone(),
            "b\u{fc}cher.example\nj\u{f6}rg@m\u{fc}nchen\u{3002}de plain.example"
        ),
        "xn--bcher-kva.example\nj\u{f6}rg@xn--mnchen-3ya.de plain.example"
    );
    assert_eq!(
        text(
            "punycode-decode",
            idn.clone(),
            "xn--bcher-kva.example\nuser@XN--mnchen-3ya.de plain.example"
        ),
        "b\u{fc}cher.example\nuser@m\u{fc}nchen.de plain.example"
    );
    // Without the option the whole input is one string, dots included.
    let whole = text("punycode-encode", json!({}), "b\u{fc}cher.example");
    assert!(whole.starts_with("bcher.example-"), "{whole}");
    assert_eq!(
        text("punycode-decode", json!({}), &whole),
        "b\u{fc}cher.example"
    );
    assert_eq!(text("punycode-encode", idn.clone(), ""), "");
    assert_eq!(text("punycode-decode", idn, ""), "");
}

#[test]
fn punycode_refusals() {
    assert_eq!(
        try_run("punycode-encode", json!({}), b"ab\xFF"),
        Err(OpError::NotUtf8 { offset: 2 })
    );
    assert_eq!(
        fail("punycode-decode", json!({}), "b\u{fc}cher".as_bytes()),
        "not an ASCII character at byte 1"
    );
    assert_eq!(
        fail("punycode-decode", json!({}), b"bcher-kv!"),
        "not a Punycode digit at byte 8"
    );
    // A number cut short, and one that overflows (RFC 3492 §6.4).
    assert_eq!(
        fail("punycode-decode", json!({}), b"bcher-kv"),
        "unfinished Punycode number at byte 6"
    );
    assert_eq!(
        fail("punycode-decode", json!({}), b"99999999999"),
        "Punycode overflow at byte 0"
    );
    assert_eq!(
        fail("punycode-decode", json!({"idn": true}), b"a.xn--kv!.b"),
        "not a Punycode digit at byte 8"
    );
    // The cap and the quadratic cost.
    let max = super::punycode::MAX_INPUT;
    for id in ["punycode-encode", "punycode-decode"] {
        let op = built(id, json!({}));
        assert!(op.apply(&vec![b'a'; max]).is_ok(), "{id}");
        assert_eq!(
            op.apply(&vec![b'a'; max + 1]),
            Err(OpError::Refused("Punycode input is over 16 KiB".into())),
            "{id}"
        );
        assert_eq!(op.cost(0), Cost::linear(0), "{id}");
        assert_eq!(op.cost(max).work, 1024 * 1024 + 257, "{id}");
    }
}

// ---- Hex dump -----------------------------------------------------------------

#[test]
fn hexdump_default_is_the_transmuter_layout() {
    // The layout pinned in `transmuter::hexdump` (hexdump -C).
    let input = b"Hello, world!\n\x00\xffABCDEFG";
    let want = "00000000  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|\n\
                00000010  41 42 43 44 45 46 47                              |ABCDEFG|\n";
    assert_eq!(run("hexdump-encode", json!({}), input), want.as_bytes());
    assert_eq!(
        run("hexdump-encode", json!({}), input),
        Transform::HexDump.apply(input).expect("never fails")
    );
    assert_eq!(run("hexdump-encode", json!({}), b""), b"");
    // Only the default arguments are the Transmuter transform.
    assert_eq!(
        built("hexdump-encode", json!({})).transform(),
        Some(Transform::HexDump)
    );
    for other in [
        json!({"width": 8}),
        json!({"upper_case": true}),
        json!({"final_length": true}),
        json!({"layout": "compact"}),
    ] {
        assert_eq!(built("hexdump-encode", other).transform(), None);
    }
    // The old Transmuter id still finds it.
    assert_eq!(
        crate::ops::resolve_builtin("hex-dump").map(|s| s.id),
        Some("hexdump-encode")
    );
}

#[test]
fn hexdump_arguments() {
    let input = b"Hello, world!\n\x00\xffABCDEFG";
    // hexdump -C ends with the total length; upper case covers the offsets.
    assert_eq!(
        text(
            "hexdump-encode",
            json!({"final_length": true, "upper_case": true, "width": 12}),
            &String::from_utf8_lossy(&input[..13])
        ),
        format!(
            "00000000  48 65 6C 6C 6F 2C 20 77  6F 72 6C 64  |Hello, world|\n\
             0000000C  21{}|!|\n\
             0000000D\n",
            " ".repeat(36)
        )
    );
    // The compact layout is CyberChef's To Hexdump (UNIX format): no gap,
    // no final newline. CyberChef leaves the final length in lower case
    // when upper case is on; hexe writes every offset the same way.
    assert_eq!(
        run(
            "hexdump-encode",
            json!({"layout": "compact", "width": 4, "final_length": true, "upper_case": true}),
            b"Hello\xFFk"
        ),
        b"00000000  48 65 6C 6C  |Hell|\n\
          00000004  6F FF 6B     |o.k|\n\
          00000007"
    );
    assert_eq!(
        refused("hexdump-encode", json!({"width": 0})).to_string(),
        "width: expected a whole number from 1 to 65536"
    );
    // The cap: a row at the limit fits, one byte less does not.
    let op = built("hexdump-encode", json!({"width": 1}));
    assert_eq!(op.apply_within(b"A", 18).map(|o| o.len()), Ok(18));
    assert_eq!(
        op.apply_within(b"A", 17),
        Err(OpError::OutputTooLarge { limit: 17 })
    );
}

#[test]
fn hexdump_decode_reads_rows_and_ignores_the_rest() {
    let dump = "00000000  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|\n\
                00000010  41 42 43 44 45 46 47                              |ABCDEFG|\n\
                00000017\n";
    assert_eq!(
        run("hexdump-decode", json!({}), dump.as_bytes()),
        b"Hello, world!\n\x00\xffABCDEFG"
    );
    // A dash in the middle (Windows debug style), upper case, CRLF.
    assert_eq!(
        run(
            "hexdump-decode",
            json!({}),
            b"0000: 48 65 6C 6C 6F 2C 20 77-6F 72 6C 64 21 0A 00 FF  Hello, world!...\r\n"
        ),
        b"Hello, world!\n\x00\xff"
    );
    // Not a hex dump: nothing, and never an error (as in CyberChef).
    for junk in [&b"hello world"[..], b"", b"\xFF\xFE 41 42", b"4142"] {
        assert_eq!(run("hexdump-decode", json!({}), junk), b"", "{junk:?}");
    }
    // A row needs no offset, only leading blanks.
    assert_eq!(run("hexdump-decode", json!({}), b" 41 42\n\t43"), b"ABC");
}

// ---- IP addresses ---------------------------------------------------------------

#[test]
fn ip_format_known_answers() {
    let convert = |from: &str, to: &str, input: &str| {
        text(
            "ip-format",
            json!({"input_format": from, "output_format": to}),
            input,
        )
    };
    // RFC 5737 TEST-NET-1 192.0.2.1 is 0xC0000201 = 3221225985 (RFC 791:
    // an address is 32 bits, most significant octet first).
    assert_eq!(convert("dotted_decimal", "hex", "192.0.2.1"), "c0000201");
    assert_eq!(
        convert("dotted_decimal", "decimal", "192.0.2.1"),
        "3221225985"
    );
    assert_eq!(
        convert("dotted_decimal", "octal", "192.0.2.1"),
        "030000001001"
    );
    assert_eq!(convert("hex", "dotted_decimal", "c0000201"), "192.0.2.1");
    assert_eq!(
        convert("hex", "dotted_decimal", "0xC0.00.02.01"),
        "192.0.2.1"
    );
    assert_eq!(
        convert("decimal", "dotted_decimal", "3221225985"),
        "192.0.2.1"
    );
    assert_eq!(
        convert("octal", "dotted_decimal", "030000001001"),
        "192.0.2.1"
    );
    // One per line; empty lines and CRLF endings are dropped.
    assert_eq!(
        convert(
            "dotted_decimal",
            "decimal",
            "0.0.0.0\r\n\n255.255.255.255\n"
        ),
        "0\n4294967295"
    );
    // The default (both dotted decimal, as in CyberChef) passes lines
    // through unchecked and drops the empty ones.
    assert_eq!(
        text("ip-format", json!({}), "not an ip\n\n1.2.3.4"),
        "not an ip\n1.2.3.4"
    );
}

#[test]
fn ip_format_refuses_what_is_not_an_address() {
    // CyberChef converts anything (300.1.1.1 becomes 2c010101); hexe names
    // the line.
    let bad = |from: &str, input: &[u8]| {
        fail(
            "ip-format",
            json!({"input_format": from, "output_format": "hex"}),
            input,
        )
    };
    assert_eq!(
        bad("dotted_decimal", b"1.2.3.4\n300.1.1.1"),
        "not an IPv4 address in dotted decimal at byte 8"
    );
    assert_eq!(
        bad("dotted_decimal", b"1.2.3"),
        "not an IPv4 address in dotted decimal at byte 0"
    );
    assert_eq!(
        bad("dotted_decimal", b"1.2.3.4.5"),
        "not an IPv4 address in dotted decimal at byte 0"
    );
    assert_eq!(
        bad("dotted_decimal", b" 1.2.3.+4"),
        "not an IPv4 address in dotted decimal at byte 1"
    );
    assert_eq!(
        bad("decimal", b"4294967296"),
        "not an IPv4 address in decimal at byte 0"
    );
    assert_eq!(
        bad("octal", b"0389"),
        "not an IPv4 address in octal at byte 0"
    );
    let to_octal = json!({"input_format": "hex", "output_format": "octal"});
    assert_eq!(
        fail("ip-format", to_octal.clone(), b"c00002"),
        "not an IPv4 address in hex at byte 0"
    );
    assert_eq!(
        fail("ip-format", to_octal, b"\xFF\xFE"),
        "not an IPv4 address in hex at byte 0"
    );
}

#[test]
fn defang_ip_known_answers() {
    let defang = |input: &str| text("defang-ip", json!({}), input);
    // RFC 5737 / RFC 3849 documentation addresses.
    assert_eq!(defang("192.0.2.1"), "192[.]0[.]2[.]1");
    assert_eq!(defang("net 198.51.100.0/24."), "net 198[.]51[.]100[.]0/24.");
    assert_eq!(defang("2001:db8::1"), "2001[:]db8[:][:]1");
    assert_eq!(
        defang("http://[2001:DB8::ff00:42:8329]:8080/ and ::1."),
        "http://[2001[:]DB8[:][:]ff00[:]42[:]8329]:8080/ and [:][:]1."
    );
    // An IPv4 tail belongs to its IPv6 address.
    assert_eq!(defang("::ffff:192.0.2.1"), "[:][:]ffff[:]192[.]0[.]2[.]1");
    // Not addresses: times, MAC addresses, scope operators, versions that
    // are no four octets, a bare `::`.
    for same in [
        "12:30:45",
        "00:1a:2b:3c:4d:5e",
        "std::dec and Foo::bar a::b_c",
        "v1.2.3 and 1.2.3",
        "a :: b",
        "999.1.1",
    ] {
        assert_eq!(defang(same), same);
    }
    // As in CyberChef, an IPv4 address is found inside a longer run of
    // digits and dots.
    assert_eq!(defang("1.2.3.4.5"), "1[.]2[.]3[.]4.5");
    // Bytes that are not UTF-8 pass through.
    assert_eq!(
        run("defang-ip", json!({}), b"\xFF10.0.0.1\xFE"),
        b"\xFF10[.]0[.]0[.]1\xFE"
    );
}

#[test]
fn fang_ip_undoes_defang_ip() {
    // No CyberChef counterpart: the inverse of Defang IP addresses.
    let fang = |input: &str| text("fang-ip", json!({}), input);
    assert_eq!(fang("192[.]0[.]2[.]1"), "192.0.2.1");
    assert_eq!(fang("2001[:]db8[:][:]1"), "2001:db8::1");
    assert_eq!(fang("[.] [:] [.[.]] [x] [."), ". : [..] [x] [.");
    assert_eq!(run("fang-ip", json!({}), b"\xFF[.]\xFE["), b"\xFF.\xFE[");
}

// ---- URLs -----------------------------------------------------------------------

#[test]
fn defang_url_known_answers() {
    // No standard and no CyberChef test file: derived by hand from the
    // behaviour CyberChef's Defang URL documents (dots, http, ://).
    let defang = |args: Value, input: &str| text("defang-url", args, input);
    assert_eq!(
        defang(json!({}), "https://example.com/a.b?x=1"),
        "hxxps[://]example[.]com/a[.]b?x=1"
    );
    assert_eq!(
        defang(
            json!({}),
            "see HTTP://Example.COM:8080/x, or mail.example.org."
        ),
        "see hxxp[://]Example[.]COM:8080/x, or mail[.]example[.]org."
    );
    // Only what looks like a URL or a domain name is touched.
    assert_eq!(
        defang(json!({}), "v1.2 at 3.14 http and :// alone, file.txt"),
        "v1.2 at 3.14 http and :// alone, file[.]txt"
    );
    assert_eq!(
        defang(
            json!({"process": "only_full_urls"}),
            "ftp://files.example.net and example.org"
        ),
        "ftp[://]files[.]example[.]net and example.org"
    );
    assert_eq!(
        defang(json!({"process": "everything"}), "v1.2 http ://"),
        "v1[.]2 hxxp [://]"
    );
    // Each rewrite can be turned off.
    assert_eq!(
        defang(json!({"escape_dots": false}), "http://example.com"),
        "hxxp[://]example.com"
    );
    assert_eq!(
        defang(json!({"escape_http": false}), "http://example.com"),
        "http[://]example[.]com"
    );
    assert_eq!(
        defang(json!({"escape_slashes": false}), "http://example.com"),
        "hxxp://example[.]com"
    );
    // A path stops at a non-ASCII byte; bytes that are not UTF-8 pass
    // through.
    assert_eq!(
        run("defang-url", json!({}), b"\xFFhttp://a.example/x.y\xFEz.w"),
        b"\xFFhxxp[://]a[.]example/x[.]y\xFEz.w"
    );
}

#[test]
fn fang_url_known_answers() {
    let fang = |args: Value, input: &str| text("fang-url", args, input);
    assert_eq!(
        fang(json!({}), "hxxps[://]example[.]com/a[.]b"),
        "https://example.com/a.b"
    );
    // As in CyberChef: anywhere in the input, and hxxp in lower case only.
    assert_eq!(fang(json!({}), "HXXP hxxp [.] [://]"), "HXXP http . ://");
    assert_eq!(
        fang(json!({"restore_dots": false}), "hxxp[://]a[.]b"),
        "http://a[.]b"
    );
    assert_eq!(
        fang(json!({"restore_http": false}), "hxxp[://]a[.]b"),
        "hxxp://a.b"
    );
    assert_eq!(
        fang(json!({"restore_slashes": false}), "hxxp[://]a[.]b"),
        "http[://]a.b"
    );
    assert_eq!(
        run("fang-url", json!({}), b"\xFF[.]hxx[://"),
        b"\xFF.hxx[://"
    );
}

// ---- New arguments on existing operations ------------------------------------------

#[test]
fn hex_encode_delimiter_prefix_and_lines() {
    // The default is unchanged: no separator, the Transmuter transform.
    assert_eq!(text("hex-encode", json!({}), "hi!"), "686921");
    assert_eq!(
        built("hex-encode", json!({})).transform(),
        Some(Transform::HexEncode)
    );
    // CyberChef's To Hex default is a space.
    assert_eq!(
        text("hex-encode", json!({"delimiter": " "}), "hi!"),
        "68 69 21"
    );
    assert_eq!(
        text("hex-encode", json!({"prefix": "\\\\x"}), "hi!"),
        "\\x68\\x69\\x21"
    );
    assert_eq!(
        text("hex-encode", json!({"delimiter": "\\r\\n"}), "hi"),
        "68\r\n69"
    );
    assert_eq!(
        text("hex-encode", json!({"delimiter": {"hex": "2d2d"}}), "hi"),
        "68--69"
    );
    // As in CyberChef, the delimiter stays in front of a line break and
    // there is none after the last byte.
    assert_eq!(
        text(
            "hex-encode",
            json!({"delimiter": " ", "bytes_per_line": 2}),
            "hello!"
        ),
        "68 65 \n6c 6c \n6f 21"
    );
    assert_eq!(
        text("hex-encode", json!({"bytes_per_line": 2}), "hello"),
        "6865\n6c6c\n6f"
    );
    assert_eq!(text("hex-encode", json!({"delimiter": ","}), ""), "");
    let op = built("hex-encode", json!({"delimiter": " "}));
    assert_eq!(op.transform(), None);
    assert_eq!(op.apply_within(b"hi!", 8), Ok(b"68 69 21".to_vec()));
    assert_eq!(
        op.apply_within(b"hi!", 7),
        Err(OpError::OutputTooLarge { limit: 7 })
    );
}

#[test]
fn hex_decode_auto_mode() {
    // The default is unchanged: known separators, anything else fails.
    assert_eq!(text("hex-decode", json!({}), "68:69 0x21"), "hi!");
    assert_eq!(
        fail("hex-decode", json!({}), b"68;69"),
        "invalid hex digit 0x3b at byte 2"
    );
    assert_eq!(
        built("hex-decode", json!({})).transform(),
        Some(Transform::HexDecode)
    );
    // CyberChef's From Hex with the Auto delimiter: anything that is not a
    // hex digit separates, a 0x separates, an odd last digit is a byte.
    let auto = json!({"mode": "auto"});
    assert_eq!(built("hex-decode", auto.clone()).transform(), None);
    assert_eq!(text("hex-decode", auto.clone(), "68;69|21"), "hi!");
    assert_eq!(text("hex-decode", auto.clone(), "0x680X69\\x21"), "hi!");
    assert_eq!(
        run("hex-decode", auto.clone(), b"1 2 abc\xFFg"),
        [0x01, 0x02, 0xab, 0x0c]
    );
    assert_eq!(run("hex-decode", auto.clone(), b"100x41"), [0x10, 0x41]);
    assert_eq!(run("hex-decode", auto, b"no hex? "), [0x0e]);
}

#[test]
fn base64_decode_strict_argument() {
    // The default is unchanged: a byte outside the alphabets fails.
    assert_eq!(text("base64-decode", json!({}), "Zm9v\nYmFy"), "foobar");
    assert!(try_run("base64-decode", json!({}), b"Zm9v!YmFy").is_err());
    assert_eq!(
        built("base64-decode", json!({})).transform(),
        Some(Transform::Base64Decode)
    );
    // CyberChef's From Base64 default removes such bytes first.
    let lenient = json!({"strict": false});
    assert_eq!(built("base64-decode", lenient.clone()).transform(), None);
    assert_eq!(
        text("base64-decode", lenient.clone(), "Zm9v!Ym*Fy\u{e9}=="),
        "foobar"
    );
    assert_eq!(
        run("base64-decode", lenient.clone(), b"Zm9v-_8="),
        b"foo\xFB\xFF"
    );
    // A lone last character holds six bits, no byte: hexe drops it
    // (CyberChef emits a byte made of those bits and padding).
    assert_eq!(text("base64-decode", lenient.clone(), "Zm9vY"), "foo");
    assert_eq!(text("base64-decode", lenient, "!"), "");
}

#[test]
fn url_encode_cyberchef_levels() {
    // The three HEXE modes are unchanged (see `url_known_answers`).
    assert_eq!(text("url-encode", json!({}), "a b&c~"), "a%20b%26c~");
    // CyberChef's URL Encode default keeps the reserved characters and %,
    // and encodes everything else that is not a letter or a digit.
    assert_eq!(
        text(
            "url-encode",
            json!({"mode": "uri"}),
            "http://a.b/c d?e=f&g#h%20-_.~\"<>"
        ),
        "http://a%2Eb/c%20d?e=f&g#h%20%2D%5F%2E%7E%22%3C%3E"
    );
    // Its "encode all special chars" keeps letters and digits only.
    assert_eq!(
        text(
            "url-encode",
            json!({"mode": "non_alphanumeric"}),
            "a/b?c=d-_.~%"
        ),
        "a%2Fb%3Fc%3Dd%2D%5F%2E%7E%25"
    );
    // HEXE's nearest mode differs from it by the unreserved punctuation.
    assert_eq!(
        text("url-encode", json!({"mode": "non_unreserved"}), "a/b-_.~"),
        "a%2Fb-_.~"
    );
    assert_eq!(
        run("url-encode", json!({"mode": "uri"}), b"\xFF\x00"),
        b"%FF%00"
    );
    for mode in ["uri", "non_alphanumeric"] {
        assert_eq!(
            built("url-encode", json!({ "mode": mode })).transform(),
            None
        );
    }
}

#[test]
fn html_named_entity_choice_is_pinned() {
    // HEXE writes the five key characters as &lt; &gt; &amp; &quot; and the
    // numeric &#x27;, and never another named entity; CyberChef's To HTML
    // Entity writes &apos; and names such as &eacute;.
    assert_eq!(
        text("html-encode", json!({}), "<>&\"'\u{e9}"),
        "&lt;&gt;&amp;&quot;&#x27;\u{e9}"
    );
    assert_eq!(
        text("html-encode", json!({"mode": "non_ascii"}), "\u{e9}"),
        "&#xe9;"
    );
    // Both spellings decode.
    assert_eq!(
        text("html-decode", json!({}), "&apos;&#x27;&eacute;&#233;"),
        "''\u{e9}\u{e9}"
    );
}

// ---- Caps and cancellation -----------------------------------------------------------

/// Arguments that make each new operation grow its input.
fn growing() -> Vec<(&'static str, Value)> {
    vec![
        ("base85-encode", json!({})),
        ("charcode-encode", json!({})),
        ("decimal-encode", json!({})),
        ("binary-encode", json!({})),
        ("octal-encode", json!({})),
        ("hexdump-encode", json!({})),
        ("hex-encode", json!({"delimiter": " "})),
        ("url-encode", json!({"mode": "non_alphanumeric"})),
        ("defang-ip", json!({})),
        ("defang-url", json!({"process": "everything"})),
    ]
}

#[test]
fn growing_operations_stop_at_the_cap() {
    let input = b"1.2.3.4 ".repeat(4096);
    for (id, args) in growing() {
        let op = built(id, args);
        let full = op.apply(&input).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(full.len() > input.len(), "{id} grows");
        // At its exact size it fits; one byte less is refused.
        assert_eq!(
            op.apply_within(&input, full.len()).map(|o| o.len()),
            Ok(full.len()),
            "{id}"
        );
        assert_eq!(
            op.apply_within(&input, full.len() - 1),
            Err(OpError::OutputTooLarge {
                limit: full.len() - 1
            }),
            "{id}"
        );
    }
}

#[test]
fn long_loops_notice_a_cancelled_run() {
    let cancelled = AtomicBool::new(true);
    let cx = OpCx {
        limit: crate::ops::MAX_OUTPUT,
        cancel: &cancelled,
        deadline: None,
        memory: crate::ops::NO_MEMORY_BUDGET,
    };
    let input = b"1.2.3.4 ".repeat(32 * 1024);
    let mut ids = growing();
    ids.extend([
        ("base85-decode", json!({})),
        ("decimal-decode", json!({"auto": true})),
        ("hex-decode", json!({"mode": "auto"})),
        ("hexdump-decode", json!({})),
        ("fang-ip", json!({})),
        ("fang-url", json!({})),
        ("base58-decode", json!({})),
        ("quoted-printable-encode", json!({})),
        ("quoted-printable-decode", json!({})),
        ("base64-decode", json!({"strict": false})),
    ]);
    for (id, args) in ids {
        let op = built(id, args);
        assert_eq!(op.run(&input, &cx), Err(OpError::Cancelled), "{id}");
    }
    // The same run goes through when it is not cancelled.
    let live = OpCx::capped(crate::ops::MAX_OUTPUT);
    assert!(built("decimal-encode", json!({}))
        .run(&input, &live)
        .is_ok());
}

// ---- Properties -----------------------------------------------------------------------

fn any_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..160),
        prop::collection::vec(prop_oneof![Just(0u8), Just(0xFF), any::<u8>()], 0..40),
        "[ -~\u{e9}\u{4e2d}\u{1F600}\n]{0,48}".prop_map(String::into_bytes),
        "[0-9a-fA-Fxz~<> .:,\\-\n]{0,64}".prop_map(String::into_bytes),
    ]
}

/// A delimiter (escaped form) that no number spelling contains.
fn safe_delimiter() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![" ", ",", ";", ":", "\\n", "\\r\\n", ", ", "\\t|\\x00"])
}

fn base58_args() -> impl Strategy<Value = Value> {
    prop_oneof![
        prop::sample::select(vec!["bitcoin", "ripple", "flickr"])
            .prop_map(|a| json!({ "alphabet": a })),
        Just(json!({"custom_alphabet": "a-zA-V0-9"})),
    ]
}

fn base85_args() -> impl Strategy<Value = Value> {
    prop_oneof![
        prop::sample::select(vec!["standard", "z85", "ipv6"])
            .prop_map(|a| json!({ "alphabet": a })),
        Just(json!({"custom_alphabet": "#-w"})),
    ]
}

/// A step's arguments with more keys added.
fn with(mut args: Value, extra: Value) -> Value {
    if let (Some(map), Value::Object(more)) = (args.as_object_mut(), extra) {
        map.extend(more);
    }
    args
}

proptest! {
    #[test]
    fn base58_round_trips(input in prop::collection::vec(any::<u8>(), 0..96), args in base58_args(), strict: bool) {
        let encoded = try_run("base58-encode", args.clone(), &input).unwrap();
        prop_assert!(encoded.is_ascii());
        let decode = with(args, json!({"remove_non_alphabet": !strict}));
        prop_assert_eq!(try_run("base58-decode", decode, &encoded).unwrap(), input);
    }

    #[test]
    fn base58_decode_never_panics(input in any_bytes(), args in base58_args(), remove: bool, limit in 0usize..200) {
        let op = built("base58-decode", with(args, json!({"remove_non_alphabet": remove})));
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
        if remove {
            // Lenient decoding of anything succeeds.
            prop_assert!(op.apply(&input).is_ok());
        }
    }

    #[test]
    fn base85_round_trips(input in prop::collection::vec(prop_oneof![Just(0u8), any::<u8>()], 0..96), args in base85_args(), delimiter: bool, strict: bool) {
        let encode = with(args.clone(), json!({"include_delimiter": delimiter}));
        let encoded = try_run("base85-encode", encode, &input).unwrap();
        prop_assert!(encoded.is_ascii());
        // Strict decoding reads what the encoder wrote, delimiters included.
        let decode = with(args, json!({"remove_non_alphabet": !strict}));
        prop_assert_eq!(try_run("base85-decode", decode, &encoded).unwrap(), input);
    }

    #[test]
    fn base85_decode_never_panics(input in any_bytes(), args in base85_args(), remove: bool, zero in prop::sample::select(vec!["z", "", "y", "~"]), limit in 0usize..200) {
        let op = built("base85-decode", with(args, json!({"remove_non_alphabet": remove, "zero_group": zero})));
        let _ = op.apply(&input);
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
    }

    #[test]
    fn charcode_round_trips(input in "\\PC{0,24}", base in 2i64..=36, delimiter in safe_delimiter()) {
        let args = json!({"base": base, "delimiter": delimiter});
        let encoded = try_run("charcode-encode", args.clone(), input.as_bytes()).unwrap();
        // One hex code without a delimiter is never longer than 17
        // characters, so the two-digit rule cannot misread it.
        prop_assert_eq!(try_run("charcode-decode", args, &encoded).unwrap(), input.into_bytes());
    }

    #[test]
    fn number_decoders_never_panic(input in any_bytes(), base in 2i64..=36, delimiter in safe_delimiter(), flag: bool, width in 1i64..=256, limit in 0usize..200) {
        for (id, args) in [
            ("charcode-encode", json!({"base": base, "delimiter": delimiter})),
            ("charcode-decode", json!({"base": base, "delimiter": delimiter})),
            ("decimal-decode", json!({"delimiter": delimiter, "signed": flag})),
            ("decimal-decode", json!({"auto": true, "signed": flag})),
            ("binary-decode", json!({"delimiter": delimiter, "byte_length": width})),
            ("binary-decode", json!({"delimiter": "", "byte_length": width})),
            ("octal-decode", json!({"delimiter": delimiter})),
        ] {
            let op = built(id, args);
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit, "{}", id);
            }
        }
    }

    #[test]
    fn decimal_round_trips(input in prop::collection::vec(any::<u8>(), 0..96), delimiter in safe_delimiter(), signed: bool, auto: bool) {
        let encoded = try_run("decimal-encode", json!({"delimiter": delimiter, "signed": signed}), &input).unwrap();
        // Unsigned text also reads back with signed values on.
        let decode = json!({"delimiter": delimiter, "signed": signed, "auto": auto});
        prop_assert_eq!(try_run("decimal-decode", decode, &encoded).unwrap(), input.clone());
        if !signed {
            let decode = json!({"delimiter": delimiter, "signed": true});
            prop_assert_eq!(try_run("decimal-decode", decode, &encoded).unwrap(), input);
        }
    }

    #[test]
    fn binary_round_trips(input in prop::collection::vec(any::<u8>(), 0..96), delimiter in prop_oneof![safe_delimiter(), Just("")], width in 8i64..=20) {
        let args = json!({"delimiter": delimiter, "byte_length": width});
        let encoded = try_run("binary-encode", args.clone(), &input).unwrap();
        prop_assert_eq!(try_run("binary-decode", args, &encoded).unwrap(), input);
    }

    #[test]
    fn octal_round_trips(input in prop::collection::vec(any::<u8>(), 0..96), delimiter in safe_delimiter()) {
        let args = json!({ "delimiter": delimiter });
        let encoded = try_run("octal-encode", args.clone(), &input).unwrap();
        prop_assert_eq!(try_run("octal-decode", args, &encoded).unwrap(), input);
    }

    #[test]
    fn quoted_printable_round_trips(input in any_bytes(), binary: bool, limit in 0usize..200) {
        let mode = if binary { "binary" } else { "text" };
        let encode = built("quoted-printable-encode", json!({ "line_breaks": mode }));
        let encoded = encode.apply(&input).unwrap();
        prop_assert!(encoded.is_ascii());
        prop_assert!(encoded.split(|&b| b == b'\n').all(|line| line.len() <= 77));
        // Lenient and strict decoding both read what the encoder wrote.
        for strict in [false, true] {
            let decoded = try_run("quoted-printable-decode", json!({ "strict": strict }), &encoded);
            prop_assert_eq!(decoded, Ok(input.clone()), "strict {}", strict);
        }
        if let Ok(out) = encode.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
    }

    #[test]
    fn quoted_printable_decode_never_panics(input in any_bytes(), strict: bool, limit in 0usize..200) {
        let op = built("quoted-printable-decode", json!({ "strict": strict }));
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
        if !strict {
            prop_assert!(op.apply(&input).is_ok());
        }
    }

    #[test]
    fn punycode_round_trips(input in "\\PC{0,24}") {
        let encoded = try_run("punycode-encode", json!({}), input.as_bytes()).unwrap();
        prop_assert!(encoded.is_ascii());
        prop_assert_eq!(try_run("punycode-decode", json!({}), &encoded).unwrap(), input.into_bytes());
    }

    #[test]
    fn punycode_domain_names_round_trip(input in "([a-wyz0-9\u{e4}\u{f6}\u{fc}\u{4e2d}\u{1F600}]{0,5}[.@ \n]){0,6}[a-wyz\u{df}]{0,4}") {
        // Labels without the ACE prefix (no `x`), ASCII dots only.
        let idn = json!({"idn": true});
        let encoded = try_run("punycode-encode", idn.clone(), input.as_bytes()).unwrap();
        prop_assert!(encoded.is_ascii() || input.contains('@'));
        // The part before an @ is kept by the encoder, so only names
        // without one are plain ASCII and decode back as a whole.
        if !input.contains('@') {
            prop_assert_eq!(try_run("punycode-decode", idn, &encoded).unwrap(), input.into_bytes());
        }
    }

    #[test]
    fn punycode_never_panics(input in any_bytes(), idn: bool, limit in 0usize..200) {
        for id in ["punycode-encode", "punycode-decode"] {
            let op = built(id, json!({ "idn": idn }));
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit, "{}", id);
            }
        }
    }

    #[test]
    fn hexdump_round_trips(input in prop::collection::vec(any::<u8>(), 0..160), compact: bool, width in 1i64..=40, upper: bool, total: bool) {
        // The canonical layout reads back up to 16 bytes a row (two columns
        // of eight); the compact one at any width.
        let width = if compact { width } else { width.min(16) };
        let layout = if compact { "compact" } else { "canonical" };
        let args = json!({"layout": layout, "width": width, "upper_case": upper, "final_length": total});
        let dump = try_run("hexdump-encode", args, &input).unwrap();
        prop_assert!(dump.is_ascii());
        prop_assert_eq!(try_run("hexdump-decode", json!({}), &dump).unwrap(), input);
    }

    #[test]
    fn hexdump_default_equals_the_transmuter(input in prop::collection::vec(any::<u8>(), 0..160)) {
        prop_assert_eq!(
            try_run("hexdump-encode", json!({}), &input).unwrap(),
            Transform::HexDump.apply(&input).unwrap()
        );
    }

    #[test]
    fn hexdump_never_panics(input in any_bytes(), width in 1i64..=65536, limit in 0usize..400) {
        let op = built("hexdump-encode", json!({ "width": width }));
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
        // Decoding never fails and never grows.
        let out = try_run("hexdump-decode", json!({}), &input).unwrap();
        prop_assert!(out.len() <= input.len());
    }

    #[test]
    fn ip_format_round_trips(addresses in prop::collection::vec(any::<u32>(), 1..6), from in 0usize..4, to in 0usize..4) {
        let formats = ["dotted_decimal", "decimal", "octal", "hex"];
        let dotted: Vec<String> = addresses.iter().map(|a| std::net::Ipv4Addr::from(*a).to_string()).collect();
        let dotted = dotted.join("\n");
        let via = |a: &str, b: &str, input: &[u8]| {
            try_run("ip-format", json!({"input_format": a, "output_format": b}), input).unwrap()
        };
        let first = via("dotted_decimal", formats[from], dotted.as_bytes());
        let second = via(formats[from], formats[to], &first);
        prop_assert_eq!(via(formats[to], "dotted_decimal", &second), dotted.into_bytes());
    }

    #[test]
    fn ip_and_url_operations_never_panic(input in any_bytes(), from in 0usize..4, to in 0usize..4, a: bool, b: bool, c: bool, process in 0usize..3, limit in 0usize..200) {
        let formats = ["dotted_decimal", "decimal", "octal", "hex"];
        let processes = ["valid_domains_and_full_urls", "only_full_urls", "everything"];
        for (id, args) in [
            ("ip-format", json!({"input_format": formats[from], "output_format": formats[to]})),
            ("defang-ip", json!({})),
            ("fang-ip", json!({})),
            ("defang-url", json!({"escape_dots": a, "escape_http": b, "escape_slashes": c, "process": processes[process]})),
            ("fang-url", json!({"restore_dots": a, "restore_http": b, "restore_slashes": c})),
        ] {
            let op = built(id, args);
            let whole = op.apply(&input);
            if id != "ip-format" {
                prop_assert!(whole.is_ok(), "{}", id);
            }
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit, "{}", id);
            }
        }
    }

    #[test]
    fn fang_ip_undoes_defang_ip_on_any_text(input in "[0-9a-f:. /\n]{0,48}|[ -Z\\\\^-~]{0,48}") {
        // (Text without brackets: nothing that already looks defanged.)
        let defanged = try_run("defang-ip", json!({}), input.as_bytes()).unwrap();
        prop_assert_eq!(try_run("fang-ip", json!({}), &defanged).unwrap(), input.into_bytes());
    }

    #[test]
    fn fang_url_undoes_defang_url(input in "[a-gi-z0-9:/. ?=\n-]{0,48}", process in 0usize..3) {
        // (Lower case without `h`: `HTTP` comes back as `http`, and text
        // that already holds `hxxp` or brackets is not what was defanged.)
        let processes = ["valid_domains_and_full_urls", "only_full_urls", "everything"];
        let defanged = try_run("defang-url", json!({"process": processes[process]}), input.as_bytes()).unwrap();
        prop_assert_eq!(try_run("fang-url", json!({}), &defanged).unwrap(), input.into_bytes());
    }

    #[test]
    fn hex_encode_with_any_layout_reads_back_in_auto_mode(
        input in prop::collection::vec(any::<u8>(), 0..96),
        delimiter in prop::sample::select(vec!["", " ", ":", ",", "\\n", "\\r\\n", ";"]),
        prefix in prop::sample::select(vec!["", "0x", "\\\\x", "%"]),
        per_line in 0i64..6,
        limit in 0usize..200,
    ) {
        let args = json!({"delimiter": delimiter, "prefix": prefix, "bytes_per_line": per_line});
        let op = built("hex-encode", args);
        let encoded = op.apply(&input).unwrap();
        prop_assert_eq!(try_run("hex-decode", json!({"mode": "auto"}), &encoded).unwrap(), input.clone());
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
    }

    #[test]
    fn hex_decode_auto_never_fails(input in any_bytes(), limit in 0usize..100) {
        let op = built("hex-decode", json!({"mode": "auto"}));
        let out = op.apply(&input).unwrap();
        prop_assert!(out.len() <= input.len());
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
    }

    #[test]
    fn lenient_base64_reads_through_junk(input in prop::collection::vec(any::<u8>(), 0..96), junk in prop::collection::vec((any::<prop::sample::Index>(), prop::sample::select(b" \n!*=\xFF.".to_vec())), 0..8), url_safe: bool) {
        let alphabet = if url_safe { "url_safe" } else { "standard" };
        let mut encoded = try_run("base64-encode", json!({ "alphabet": alphabet }), &input).unwrap();
        for (at, byte) in junk {
            encoded.insert(at.index(encoded.len() + 1), byte);
        }
        prop_assert_eq!(try_run("base64-decode", json!({"strict": false}), &encoded).unwrap(), input);
    }

    #[test]
    fn lenient_base64_never_panics(input in any_bytes(), limit in 0usize..100) {
        let op = built("base64-decode", json!({"strict": false}));
        let _ = op.apply(&input);
        if let Ok(out) = op.apply_within(&input, limit) {
            prop_assert!(out.len() <= limit);
        }
    }

    #[test]
    fn cyberchef_url_levels_decode_back(input in prop::collection::vec(any::<u8>(), 0..96), limit in 0usize..200) {
        let op = built("url-encode", json!({"mode": "non_alphanumeric"}));
        let encoded = op.apply(&input).unwrap();
        prop_assert_eq!(try_run("url-decode", json!({"strict": true}), &encoded).unwrap(), input.clone());
        // The `uri` level keeps a literal `%`, so it only decodes back when
        // the input has none.
        let uri = built("url-encode", json!({"mode": "uri"}));
        if !input.contains(&b'%') {
            let encoded = uri.apply(&input).unwrap();
            prop_assert_eq!(try_run("url-decode", json!({}), &encoded).unwrap(), input.clone());
        }
        for op in [op, uri] {
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit);
            }
        }
    }
}

#[test]
fn custom_alphabets_are_written_with_ranges_and_escapes() {
    // `\-` is a literal hyphen (the escaped byte format is not in play: the
    // alphabet is read as plain text); a trailing `-` is literal too.
    let z85 = "0-9a-zA-Z.\\-:+=^!/*?&<>()[]{}@%$#";
    let custom = json!({ "custom_alphabet": z85 });
    let bytes = unhex("864FD26FB559F75B");
    assert_eq!(run("base85-encode", custom.clone(), &bytes), b"HelloWorld");
    assert_eq!(run("base85-decode", custom, b"HelloWorld"), bytes);
    for (bad, why) in [
        ("z-a", "custom_alphabet: range at 0 runs backwards"),
        (
            "!-u!",
            "custom_alphabet: the alphabet must have exactly 85 characters",
        ),
        (
            "!-t!",
            "custom_alphabet: a character is in the alphabet twice",
        ),
    ] {
        assert_eq!(
            refused("base85-encode", json!({ "custom_alphabet": bad })).to_string(),
            why
        );
    }
    let e = refused(
        "base85-decode",
        json!({"custom_alphabet": {"escaped": "\\x80-\\xd4"}}),
    );
    assert_eq!(e.to_string(), "custom_alphabet: the alphabet must be ASCII");
}

proptest! {
    #[test]
    fn any_delimiter_bytes_build_and_never_panic(
        delimiter in prop::collection::vec(any::<u8>(), 0..6),
        input in any_bytes(),
        limit in 0usize..200,
    ) {
        let hex: String = delimiter.iter().map(|b| format!("{b:02x}")).collect();
        let args = json!({"delimiter": {"hex": hex}});
        for id in [
            "hex-encode", "charcode-encode", "charcode-decode", "decimal-encode",
            "decimal-decode", "binary-encode", "binary-decode", "octal-encode", "octal-decode",
        ] {
            match (lookup(id).unwrap().build)(&args) {
                Ok(op) => {
                    let _ = op.apply(&input);
                    if let Ok(out) = op.apply_within(&input, limit) {
                        prop_assert!(out.len() <= limit, "{}", id);
                    }
                }
                // Only the number decoders refuse, and only an empty one.
                Err(e) => {
                    prop_assert!(delimiter.is_empty() && id.ends_with("-decode"), "{}: {}", id, e);
                    prop_assert_eq!(e.key(), Some("delimiter"));
                }
            }
        }
    }

    #[test]
    fn any_custom_alphabet_builds_or_is_refused_by_name(written in "[ -~]{0,12}|[!-z]-[!-z]{0,3}", input in any_bytes()) {
        for id in ["base58-encode", "base58-decode", "base85-encode", "base85-decode"] {
            match (lookup(id).unwrap().build)(&json!({ "custom_alphabet": written })) {
                Ok(op) => { let _ = op.apply(&input); }
                Err(e) => prop_assert_eq!(e.key(), Some("custom_alphabet"), "{}", id),
            }
        }
    }
}
