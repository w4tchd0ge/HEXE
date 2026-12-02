//! Known-answer, parity, refusal and no-panic tests for the logic operations.
//!
//! No standard publishes test vectors for byte-wise ADD, AND, shifts or
//! rotations. The known answers here are worked by hand from the definition
//! of each operation (two's-complement bytes, arithmetic modulo 256), the
//! rotations are checked against an independent oracle (Rust's
//! `u8::rotate_left` / `rotate_right`, and for the carry form the rotation
//! of the whole input read as one big-endian integer), and CyberChef's own
//! pairs are in `testdata/cyberchef/logic.toml`.

use std::sync::atomic::AtomicBool;

use proptest::prelude::*;
use serde_json::{json, Value};

use super::CATALOG;
use crate::ops::{lookup, ArgsError, OpCx, OpError, OpGroup, OpRegistry, OpSpec, Operation};
use crate::recipe::{Profile, Recipe, RecipeOp};

// ---- helpers ---------------------------------------------------------------

fn spec(id: &str) -> &'static OpSpec {
    lookup(id).unwrap_or_else(|| panic!("{id} is registered"))
}

fn build(id: &str, args: Value) -> Box<dyn Operation> {
    (spec(id).build)(&args).unwrap_or_else(|e| panic!("{id} builds: {e}"))
}

fn refuse(id: &str, args: Value) -> ArgsError {
    match (spec(id).build)(&args) {
        Ok(_) => panic!("{id} must not build from {args}"),
        Err(e) => e,
    }
}

fn run(id: &str, args: Value, input: &[u8]) -> Vec<u8> {
    build(id, args)
        .apply(input)
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// `run` with the result as lower-case hex.
fn h(id: &str, args: Value, input: &[u8]) -> String {
    hex(&run(id, args, input))
}

fn unhex(s: &str) -> Vec<u8> {
    let digits: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).expect("ascii"), 16).expect("hex"))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A run context whose cancel flag is already set.
fn cancelled(flag: &AtomicBool) -> OpCx<'_> {
    OpCx {
        limit: usize::MAX,
        cancel: flag,
        deadline: None,
        memory: crate::ops::NO_MEMORY_BUDGET,
    }
}

const IDS: [&str; 9] = [
    "add",
    "sub",
    "and",
    "or",
    "not",
    "shift-left",
    "shift-right",
    "rotate-left",
    "rotate-right",
];

// ---- the group -------------------------------------------------------------

#[test]
fn the_catalog_lists_the_nine_operations_in_order() {
    let ids: Vec<&str> = CATALOG.iter().map(|s| s.id).collect();
    assert_eq!(ids, IDS);
    for id in IDS {
        assert_eq!(spec(id).group, OpGroup::Logic);
    }
    // CyberChef's names resolve.
    for (name, id) in [
        ("ADD", "add"),
        ("SUB", "sub"),
        ("AND", "and"),
        ("OR", "or"),
        ("NOT", "not"),
        ("Bit shift left", "shift-left"),
        ("Bit shift right", "shift-right"),
        ("Rotate left", "rotate-left"),
        ("Rotate right", "rotate-right"),
    ] {
        let def = OpRegistry::builtin().resolve(name).expect(name);
        assert_eq!(def.meta().id, id);
    }
    // XOR is the crypto group's, with its schemes; there is no second one.
    assert_eq!(spec("xor").group, OpGroup::Crypto);
}

#[test]
fn every_operation_builds_from_nothing_and_from_its_defaults() {
    for id in IDS {
        let s = spec(id);
        let empty = build(id, json!({}));
        let defaults = build(id, s.default_args());
        for sample in [&b""[..], b"Hello, World!", b"\xFF\x00\x80 binary"] {
            let out = empty.apply(sample);
            assert_eq!(out, defaults.apply(sample), "{id}");
            assert_eq!(out.map(|o| o.len()), Ok(sample.len()), "{id}");
        }
        assert_eq!(s.summarize(&s.default_args()), "", "{id}");
        assert!(s.help.len() <= 60, "{id}");
        assert!(s.args.iter().all(|a| !a.secret && !a.required), "{id}");
        assert_eq!(empty.id(), id);
    }
}

/// What `ops::tests::strict_arguments` checks, for this group, with a value
/// no argument type accepts.
#[test]
fn arguments_are_strict() {
    for id in IDS {
        let s = spec(id);
        assert_eq!(
            refuse(id, json!({"flags": "g"})),
            ArgsError::UnknownArgument {
                key: "flags".into()
            }
        );
        assert_eq!(refuse(id, json!([])), ArgsError::NotAnObject);
        assert_eq!(refuse(id, Value::Null), ArgsError::NotAnObject);
        for arg in s.args {
            let e = refuse(id, json!({ arg.key: [] }));
            assert_eq!(e.key(), Some(arg.key), "{id} {}", arg.key);
        }
    }
}

#[test]
fn every_operation_respects_the_cap_and_cancellation() {
    for id in IDS {
        let op = build(id, json!({}));
        assert_eq!(op.apply_within(&[0x5a; 10], 10).expect("fits").len(), 10);
        assert_eq!(
            op.apply_within(&[0x5a; 10], 9),
            Err(OpError::OutputTooLarge { limit: 9 }),
            "{id}"
        );
        let flag = AtomicBool::new(true);
        assert_eq!(op.run(b"abc", &cancelled(&flag)), Err(OpError::Cancelled));
        // Linear work, nothing held: every profile runs them.
        let mut r = Recipe::new("t");
        r.operations.push(RecipeOp::new(id));
        assert!(r.build(OpRegistry::builtin(), Profile::Payload).is_ok());
    }
    // A long input is checked more than once, and still finishes.
    let big = vec![0x0f; 3 * super::CHECK_EVERY + 5];
    assert_eq!(
        run("rotate-left", json!({"carry": true}), &big).len(),
        big.len()
    );
}

// ---- CyberChef's own pairs -------------------------------------------------

#[test]
fn cyberchef_logic_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/logic.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 15);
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
            data = built.apply(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        if failed {
            continue;
        }
        assert!(
            case.get("build_error").is_none(),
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
    // The odd-digit hex key.
    assert_eq!(differences, 1);
}

// ---- add, sub, and, or -------------------------------------------------------

#[test]
fn add_and_sub_wrap_around_modulo_256() {
    // Hand-worked: 01+01, 7f+01 (no sign), ff+02 = 0x101 → 01, 80+80 = 0x100 → 00.
    assert_eq!(
        h("add", json!({"key": "01010280"}), &unhex("017fff80")),
        "02800100"
    );
    assert_eq!(
        h("sub", json!({"key": "01010280"}), &unhex("0280 0100")),
        "017fff80"
    );
    // 00 - 01 = ff, 10 - 20 = f0.
    assert_eq!(h("sub", json!({"key": "0120"}), &unhex("0010")), "fff0");
    // The key repeats from its first byte.
    assert_eq!(
        h("add", json!({"key": "0102"}), &unhex("0000000000")),
        "0102010201"
    );
    // Other key formats read the same bytes.
    assert_eq!(
        h("add", json!({"key": {"decimal": "1 2"}}), b"aa"),
        h("add", json!({"key": {"utf8": "\u{1}\u{2}"}}), b"aa")
    );
    assert_eq!(h("add", json!({"key": {"base64": "AQI="}}), b"aa"), "6263");
}

#[test]
fn and_and_or_follow_their_truth_tables() {
    // Bit by bit: 1100 with 1010 → AND 1000, OR 1110 (in both nibbles).
    assert_eq!(h("and", json!({"key": "aa"}), &[0xcc]), "88");
    assert_eq!(h("or", json!({"key": "aa"}), &[0xcc]), "ee");
    // A mask of all ones and of zeros.
    assert_eq!(h("and", json!({"key": "ff00"}), &unhex("1234")), "1200");
    assert_eq!(h("or", json!({"key": "ff00"}), &unhex("1234")), "ff34");
    // Upper-case ASCII letters by clearing bit 5, lower-case by setting it.
    assert_eq!(run("and", json!({"key": "df"}), b"hexe"), b"HEXE");
    assert_eq!(run("or", json!({"key": "20"}), b"HEXE"), b"hexe");
}

#[test]
fn an_empty_key_leaves_the_input_unchanged() {
    let input = b"\x00\x7f\x80\xffkey";
    for id in ["add", "sub", "and", "or"] {
        assert_eq!(run(id, json!({}), input), input, "{id}");
        assert_eq!(run(id, json!({"key": ""}), input), input, "{id}");
        assert_eq!(run(id, json!({"key": {"utf8": ""}}), input), input, "{id}");
    }
    // A deliberate difference: CyberChef reads an empty key as `00`, so its
    // AND turns every byte to zero; hexe keeps the input (the lanes rule:
    // an empty key returns the input), so a freshly added step is neutral.
    assert_ne!(run("and", json!({}), input), vec![0; input.len()]);
}

#[test]
fn keyed_operations_refuse_a_bad_key_naming_it() {
    for id in ["add", "sub", "and", "or"] {
        assert_eq!(
            refuse(id, json!({"key": "abc"})).to_string(),
            "key: hex: odd number of digits"
        );
        let e = refuse(id, json!({ "key": "00".repeat(4097) }));
        assert_eq!(e.key(), Some("key"), "{id}");
        assert_eq!(run(id, json!({ "key": "00".repeat(4096) }), b"x").len(), 1);
    }
}

// ---- not ---------------------------------------------------------------------

#[test]
fn not_inverts_every_byte() {
    assert_eq!(
        h("not", json!({}), &unhex("00ff0ff0 5a a5 80 7f")),
        "ff00f00fa55a7f80"
    );
    // Every byte: NOT b is 255 - b.
    let all: Vec<u8> = (0..=255).collect();
    let out = run("not", json!({}), &all);
    for (b, n) in all.iter().zip(&out) {
        assert_eq!(*n, 255 - b);
    }
    assert_eq!(
        refuse("not", json!({"key": "ff"})),
        ArgsError::UnknownArgument { key: "key".into() }
    );
}

// ---- shift-left, shift-right -------------------------------------------------

#[test]
fn shifts_lose_the_bits_shifted_out() {
    // 1000_0001 << 1 = 0000_0010; << 7 keeps only the low bit, at the top.
    assert_eq!(h("shift-left", json!({}), &unhex("81 61")), "02c2");
    assert_eq!(
        h("shift-left", json!({"amount": 7}), &unhex("81 fe")),
        "8000"
    );
    assert_eq!(h("shift-left", json!({"amount": 0}), &unhex("81")), "81");
    assert_eq!(h("shift-right", json!({}), &unhex("81 c2")), "4061");
    assert_eq!(
        h("shift-right", json!({"amount": 7}), &unhex("80 7f")),
        "0100"
    );
    for id in ["shift-left", "shift-right"] {
        assert_eq!(refuse(id, json!({"amount": 8})).key(), Some("amount"));
        assert_eq!(refuse(id, json!({"amount": -1})).key(), Some("amount"));
    }
}

#[test]
fn arithmetic_shift_right_keeps_the_top_bit_as_cyberchef_does() {
    let a = |amount: i64, input: &str| {
        h(
            "shift-right",
            json!({"amount": amount, "mode": "arithmetic"}),
            &unhex(input),
        )
    };
    // By 1 it is a sign-extending shift: aa → d5, 80 → c0, 7f → 3f.
    assert_eq!(a(1, "aa 80 7f"), "d5c03f");
    // CyberChef's rule for larger amounts: the top bit stays, the bits
    // below it are zeros, not copies of it (f0 >> 2 → bc, not fc).
    assert_eq!(a(2, "f0"), "bc");
    assert_eq!(a(7, "ff 80 7f"), "818100");
    // A deliberate difference: by 0 the byte is unchanged (CyberChef's XOR
    // of the top bit clears it: 80 → 00 there).
    assert_eq!(a(0, "80 ff"), "80ff");
}

// ---- rotate-left, rotate-right -----------------------------------------------

#[test]
fn rotations_bring_the_bits_back_round() {
    // 1000_0001 rotl 1 = 0000_0011, rotr 1 = 1100_0000.
    assert_eq!(h("rotate-left", json!({}), &unhex("81")), "03");
    assert_eq!(h("rotate-right", json!({}), &unhex("81")), "c0");
    // Only the amount modulo 8 matters.
    for amount in [0, 8, 800] {
        assert_eq!(h("rotate-left", json!({"amount": amount}), &[0x81]), "81");
    }
    assert_eq!(
        h("rotate-left", json!({"amount": 9}), &[0x81]),
        h("rotate-left", json!({"amount": 1}), &[0x81])
    );
    // A deliberate difference: a negative amount is refused (CyberChef
    // ignores it without carry and gives a meaningless result with it).
    for id in ["rotate-left", "rotate-right"] {
        assert_eq!(refuse(id, json!({"amount": -1})).key(), Some("amount"));
    }
}

#[test]
fn rotations_with_carry_rotate_the_whole_input() {
    // 0x8001 rotl 1 = 0x0003; rotr 1 = 0xc000.
    assert_eq!(
        h("rotate-left", json!({"carry": true}), &unhex("8001")),
        "0003"
    );
    assert_eq!(
        h("rotate-right", json!({"carry": true}), &unhex("8001")),
        "c000"
    );
    // One byte rotates on its own.
    assert_eq!(
        h("rotate-left", json!({"carry": true, "amount": 3}), &[0x81]),
        "0c"
    );
    // A deliberate difference: an empty input stays empty (CyberChef's
    // Rotate right with carry gives one zero byte).
    for id in ["rotate-left", "rotate-right"] {
        assert_eq!(run(id, json!({"carry": true, "amount": 3}), b""), b"");
    }
}

/// The whole-input rotation of `bytes` (at most 16), as a big-endian
/// integer of `8 * len` bits rotated left by `n`.
fn oracle_rotl(bytes: &[u8], n: u32) -> Vec<u8> {
    let bits = 8 * bytes.len() as u32;
    if bits == 0 {
        return Vec::new();
    }
    let value = bytes.iter().fold(0u128, |v, &b| (v << 8) | u128::from(b));
    let mask = if bits == 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    };
    let n = n % bits;
    let rotated = if n == 0 {
        value
    } else {
        ((value << n) | (value >> (bits - n))) & mask
    };
    let all = rotated.to_be_bytes();
    all[16 - bytes.len()..].to_vec()
}

// ---- properties --------------------------------------------------------------

fn key_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..24)
}

proptest! {
    #[test]
    fn not_twice_is_the_identity(input in prop::collection::vec(any::<u8>(), 0..300)) {
        let not = build("not", json!({}));
        let once = not.apply(&input).unwrap();
        prop_assert_eq!(not.apply(&once).unwrap(), input);
    }

    #[test]
    fn rotate_left_then_right_is_the_identity(
        input in prop::collection::vec(any::<u8>(), 0..300),
        amount in 0i64..1000,
        carry in any::<bool>(),
    ) {
        let args = json!({"amount": amount, "carry": carry});
        let left = run("rotate-left", args.clone(), &input);
        prop_assert_eq!(run("rotate-right", args.clone(), &left), input.clone());
        let right = run("rotate-right", args, &input);
        prop_assert_eq!(run("rotate-left", json!({"amount": amount, "carry": carry}), &right), input);
    }

    #[test]
    fn rotations_match_the_oracles(
        input in prop::collection::vec(any::<u8>(), 0..=16),
        amount in 0u32..64,
    ) {
        let n = amount % 8;
        let per_byte: Vec<u8> = input.iter().map(|b| b.rotate_left(n)).collect();
        prop_assert_eq!(run("rotate-left", json!({"amount": amount}), &input), per_byte);
        let per_byte: Vec<u8> = input.iter().map(|b| b.rotate_right(n)).collect();
        prop_assert_eq!(run("rotate-right", json!({"amount": amount}), &input), per_byte);
        prop_assert_eq!(
            run("rotate-left", json!({"amount": amount, "carry": true}), &input),
            oracle_rotl(&input, n)
        );
        let bits = 8 * input.len() as u32;
        let back = if bits == 0 { 0 } else { bits - n % bits };
        prop_assert_eq!(
            run("rotate-right", json!({"amount": amount, "carry": true}), &input),
            oracle_rotl(&input, back)
        );
    }

    #[test]
    fn sub_undoes_add_and_keyed_ops_match_their_definition(
        input in prop::collection::vec(any::<u8>(), 0..300),
        key in key_bytes(),
    ) {
        let args = json!({"key": hex(&key)});
        let added = run("add", args.clone(), &input);
        prop_assert_eq!(run("sub", args.clone(), &added), input.clone());
        for (id, f) in [
            ("add", u8::wrapping_add as fn(u8, u8) -> u8),
            ("sub", u8::wrapping_sub),
            ("and", |a, b| a & b),
            ("or", |a, b| a | b),
        ] {
            let expected: Vec<u8> = if key.is_empty() {
                input.clone()
            } else {
                input.iter().zip(key.iter().cycle()).map(|(&a, &b)| f(a, b)).collect()
            };
            prop_assert_eq!(run(id, args.clone(), &input), expected, "{}", id);
        }
    }

    #[test]
    fn shifts_match_their_definition(
        input in prop::collection::vec(any::<u8>(), 0..100),
        amount in 0u32..=7,
    ) {
        let n = i64::from(amount);
        let left: Vec<u8> = input.iter().map(|b| b << amount).collect();
        prop_assert_eq!(run("shift-left", json!({"amount": n}), &input), left);
        let logical: Vec<u8> = input.iter().map(|b| b >> amount).collect();
        prop_assert_eq!(run("shift-right", json!({"amount": n}), &input), logical);
        let arithmetic: Vec<u8> = input.iter().map(|b| (b >> amount) | (b & 0x80)).collect();
        prop_assert_eq!(
            run("shift-right", json!({"amount": n, "mode": "arithmetic"}), &input),
            arithmetic
        );
    }

    /// Arbitrary bytes with arbitrary (valid or not) arguments: a build either
    /// works or names the argument it refuses; a run never panics, keeps the
    /// length and never passes the cap.
    #[test]
    fn no_operation_panics_or_passes_the_cap(
        id in prop::sample::select(IDS.to_vec()),
        input in prop::collection::vec(any::<u8>(), 0..300),
        key in key_bytes(),
        amount in -10i64..2_000_000,
        carry in any::<bool>(),
        mode in prop::sample::select(vec!["logical", "arithmetic", "other"]),
        limit in 0usize..400,
    ) {
        let args = match id {
            "add" | "sub" | "and" | "or" => json!({"key": hex(&key)}),
            "not" => json!({}),
            "shift-left" => json!({"amount": amount}),
            "shift-right" => json!({"amount": amount, "mode": mode}),
            _ => json!({"amount": amount, "carry": carry}),
        };
        match (spec(id).build)(&args) {
            Ok(op) => {
                let _ = format!("{op:?}");
                match op.apply_within(&input, limit) {
                    Ok(out) => {
                        prop_assert!(out.len() <= limit);
                        prop_assert_eq!(out.len(), input.len());
                    }
                    Err(e) => prop_assert_eq!(e, OpError::OutputTooLarge { limit }),
                }
            }
            Err(e) => prop_assert!(e.key().is_some(), "{}: {}", id, e),
        }
    }
}
