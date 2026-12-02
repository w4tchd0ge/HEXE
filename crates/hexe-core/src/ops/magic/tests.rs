//! Magic tests: the check table, layered inputs and their rankings,
//! CyberChef's own Magic cases (`testdata/cyberchef/magic.toml`), hostile
//! inputs against the caps, cancellation, determinism and the profiles.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::ops::{lookup, OpCx, OpRegistry};
use crate::recipe::{Profile, Recipe, RecipeError, RecipeOp};

// ---- helpers ---------------------------------------------------------------

fn enc(id: &str, args: Value, input: &[u8]) -> Vec<u8> {
    let spec = lookup(id).unwrap_or_else(|| panic!("{id} is registered"));
    (spec.build)(&args)
        .unwrap_or_else(|e| panic!("{id} builds: {e}"))
        .apply(input)
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn opts(depth: u8) -> MagicOptions {
    MagicOptions {
        depth,
        ..MagicOptions::default()
    }
}

fn run(input: &[u8], o: &MagicOptions) -> MagicReport {
    search(input, o, &OpCx::capped(crate::ops::MAX_OUTPUT)).expect("not cancelled")
}

fn ops_of(c: &MagicCandidate) -> Vec<&str> {
    c.steps.iter().map(|s| s.op.as_str()).collect()
}

fn top(r: &MagicReport) -> Vec<&str> {
    r.candidates.first().map(ops_of).unwrap_or_default()
}

/// Runs a candidate's recipe through the real recipe executor.
fn replay(input: &[u8], c: &MagicCandidate) -> Vec<u8> {
    let mut r = Recipe::new("magic");
    for s in &c.steps {
        r.operations
            .push(RecipeOp::new(&s.op).with_args(s.args.clone()));
    }
    r.build(OpRegistry::builtin(), Profile::Workbench)
        .expect("a suggested recipe builds")
        .apply(input)
        .expect("a suggested recipe runs")
}

const CERT: &str = "-----BEGIN CERTIFICATE-----
MIIBLDCB36ADAgECAghWAUdKKo3DMDAFBgMrZXAwGTEXMBUGA1UEAwwOSUVURiBUZX
N0IERlbW8wHhcNMTYwODAxMTIxOTI0WhcNNDAxMjMxMjM1OTU5WjAZMRcwFQYDVQQD
DA5JRVRGIFRlc3QgRGVtbzAqMAUGAytlbgMhAIUg8AmJMKdUdIt93LQ+91oNvzoNJj
ga9OukqY6qm05qo0UwQzAPBgNVHRMBAf8EBTADAQEAMA4GA1UdDwEBAAQEAwIDCDAg
BgNVHQ4BAQAEFgQUmx9e7e0EM4Xk97xiPFl1uQvIuzswBQYDK2VwA0EAryMB/t3J5v
/BzKc9dNZIpDmAgs3babFOTQbs+BolzlDUwsPrdGxO3YNGhW7Ibz3OGhhlxXrCe1Cg
w1AH9efZBw==
-----END CERTIFICATE-----
";

const TEXT: &[u8] = b"The quick brown fox jumps over the lazy dog, and then it naps in the sun.";

// ---- the check table -------------------------------------------------------

#[test]
fn every_check_names_a_registered_operation_compiles_and_builds() {
    let mut total = 0;
    for (id, list) in checks::TABLE {
        let spec = lookup(id).unwrap_or_else(|| panic!("{id}: no such operation"));
        for c in list.iter() {
            total += 1;
            if !c.pattern.is_empty() {
                compile_check(c.pattern, c.case_insensitive)
                    .unwrap_or_else(|e| panic!("{id}: {}: {e}", c.pattern));
            }
            if let Some(o) = c.output {
                compile_check(o, c.case_insensitive).unwrap_or_else(|e| panic!("{id}: {e}"));
            }
            let (_, built) = build_check(spec, c.args).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(built.class(), OpClass::Plain, "{id}");
            assert!(!spec.group.eq(&OpGroup::Flow), "{id}");
        }
    }
    assert_eq!(prepared_checks(), total, "every check is usable");
    // The registry carries them on the operation's metadata.
    let meta = OpDef::meta(lookup("base64-decode").expect("registered"));
    assert_eq!(meta.checks.len(), 2);
    assert!(OpDef::meta(lookup("md5").expect("registered"))
        .checks
        .is_empty());
    assert_eq!(operations_with_checks().len(), checks::TABLE.len());
}

#[test]
fn a_check_pattern_must_be_anchored_and_small() {
    assert!(compile_check("abc", false).is_err());
    assert!(compile_check(&format!("^{}", "a".repeat(MAX_CHECK_PATTERN)), false).is_err());
    assert!(compile_check("^(", false).is_err());
    assert!(compile_check(r"^\x1f\x8b", false)
        .expect("compiles")
        .is_match(b"\x1f\x8b\x08"));
}

#[test]
fn magic_is_in_the_registry_and_resolves_by_name() {
    let spec = lookup("magic").expect("registered");
    assert_eq!(spec.group, OpGroup::Extract);
    assert!(OpRegistry::builtin().resolve("Magic").is_some());
}

// ---- layered inputs ----------------------------------------------------------

#[test]
fn base64_of_gzip_of_hex_of_text() {
    let hex = enc("hex-encode", json!({}), TEXT);
    let gz = enc("gzip-encode", json!({}), &hex);
    let input = enc("base64-encode", json!({}), &gz);
    let r = run(&input, &opts(3));
    assert_eq!(
        top(&r),
        ["base64-decode", "gzip-decode", "hex-decode"],
        "{}",
        r.render(&opts(3))
    );
    assert_eq!(replay(&input, &r.candidates[0]), TEXT);
    assert_eq!(r.candidates[0].language.as_deref(), Some("English"));
}

#[test]
fn url_of_base64_of_text() {
    let b64 = enc("base64-encode", json!({}), TEXT);
    let input = enc("url-encode", json!({"mode": "all_chars"}), &b64);
    let r = run(&input, &opts(3));
    assert_eq!(
        top(&r),
        ["url-decode", "base64-decode"],
        "{}",
        r.render(&opts(3))
    );
    assert_eq!(replay(&input, &r.candidates[0]), TEXT);
}

#[test]
fn a_jwt_decodes_to_its_payload() {
    let token = b"eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
    let r = run(token, &opts(2));
    assert_eq!(top(&r), ["jwt-decode"], "{}", r.render(&opts(2)));
    let out = replay(token, &r.candidates[0]);
    assert!(String::from_utf8_lossy(&out).contains("John Doe"));
}

#[test]
fn a_pem_certificate_is_parsed() {
    let r = run(CERT.as_bytes(), &opts(2));
    assert_eq!(top(&r), ["x509-parse"], "{}", r.render(&opts(2)));
    assert!(r.candidates[0].useful);
    // PEM to hex is offered too.
    assert!(r.candidates.iter().any(|c| ops_of(c) == ["pem-to-hex"]));
}

#[test]
fn compressed_layers_are_found_by_their_magic_bytes() {
    for (id, args, want) in [
        ("gzip-encode", json!({}), "gzip-decode"),
        ("zlib-encode", json!({}), "zlib-decode"),
        ("lzma-encode", json!({"format": "xz"}), "lzma-decode"),
        ("lz4-encode", json!({}), "lz4-decode"),
    ] {
        let input = enc(id, args, TEXT);
        let r = run(&input, &opts(1));
        assert_eq!(top(&r), [want], "{id}: {}", r.render(&opts(1)));
        assert_eq!(replay(&input, &r.candidates[0]), TEXT, "{id}");
    }
}

#[test]
fn simple_codecs_rank_first() {
    let cases: Vec<(&str, Value, &str)> = vec![
        ("base32-encode", json!({}), "base32-decode"),
        ("base58-encode", json!({}), "base58-decode"),
        ("binary-encode", json!({}), "binary-decode"),
        ("decimal-encode", json!({}), "decimal-decode"),
        (
            "quoted-printable-encode",
            json!({}),
            "quoted-printable-decode",
        ),
        ("html-encode", json!({"mode": "all_chars"}), "html-decode"),
    ];
    let text = "Ünïcödé text with some words in it, too";
    for (id, args, want) in cases {
        let input = enc(id, args, text.as_bytes());
        let r = run(&input, &opts(2));
        assert_eq!(top(&r), [want], "{id}: {}", r.render(&opts(2)));
        assert_eq!(replay(&input, &r.candidates[0]), text.as_bytes(), "{id}");
    }
}

#[test]
fn depth_zero_only_describes_the_input() {
    let r = run(b"48656c6c6f", &opts(0));
    assert_eq!(r.candidates.len(), 1);
    assert!(r.candidates[0].steps.is_empty());
    assert!(r.candidates[0].matching.iter().any(|m| m == "hex-decode"));
    assert_eq!(r.calls, 0);
}

#[test]
fn a_crib_keeps_only_results_that_contain_it() {
    let input = enc("base64-encode", json!({}), b"user=admin;role=guest");
    let o = MagicOptions {
        crib: "ROLE=".to_owned(),
        ..opts(2)
    };
    let r = run(&input, &o);
    assert!(!r.candidates.is_empty());
    assert!(r.candidates.iter().all(|c| c.crib));
    assert_eq!(top(&r), ["base64-decode"]);
    let none = run(
        &input,
        &MagicOptions {
            crib: "absent".to_owned(),
            ..opts(2)
        },
    );
    assert!(none.candidates.is_empty());
    assert!(none.render(&o).starts_with("Nothing of interest"));
}

#[test]
fn intensive_mode_finds_a_single_byte_xor() {
    let input = enc("xor", json!({"key": "2a"}), TEXT);
    let plain = run(&input, &opts(1));
    assert!(plain.candidates.iter().all(|c| ops_of(c) != ["xor"]));
    let o = MagicOptions {
        intensive: true,
        ..opts(1)
    };
    let r = run(&input, &o);
    assert_eq!(top(&r), ["xor"], "{}", r.render(&o));
    assert_eq!(r.candidates[0].steps[0].args, json!({"key": "2a"}));
    assert_eq!(replay(&input, &r.candidates[0]), TEXT);
}

// ---- CyberChef's own cases ---------------------------------------------------

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

#[test]
fn cyberchef_magic_cases() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/magic.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 17);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let input = match (case.get("input"), case.get("input_hex")) {
            (Some(t), _) => t.as_str().expect("text").as_bytes().to_vec(),
            (None, Some(h)) => unhex(h.as_str().expect("hex")),
            _ => panic!("{name}: no input"),
        };
        let flag = |k: &str| case.get(k).and_then(toml::Value::as_bool).unwrap_or(false);
        let o = MagicOptions {
            depth: u8::try_from(case["depth"].as_integer().expect("depth")).expect("small"),
            intensive: flag("intensive"),
            extensive_language: flag("extensive"),
            crib: String::new(),
        };
        let r = run(&input, &o);
        let text = r.render(&o);
        if flag("empty") {
            assert!(r.candidates.is_empty(), "{name}: {text}");
            // Upstream: "Nothing of interest…"; an empty input says so (QA-TX17-T6).
            assert!(text.starts_with("Nothing"), "{name}");
        }
        if let Some(want) = case.get("top").and_then(toml::Value::as_array) {
            let want: Vec<&str> = want.iter().filter_map(toml::Value::as_str).collect();
            assert_eq!(top(&r), want, "{name}: {text}");
        }
        if let Some(s) = case.get("contains").and_then(toml::Value::as_str) {
            assert!(text.contains(s), "{name}: {s:?} not in {text}");
        }
        if let Some(op) = case.get("matching").and_then(toml::Value::as_str) {
            assert!(
                r.candidates
                    .iter()
                    .any(|c| c.matching.iter().any(|m| m == op)),
                "{name}: {text}"
            );
        }
        if let Some(op) = case.get("not_matching").and_then(toml::Value::as_str) {
            assert!(!text.contains(op), "{name}: {text}");
            assert!(
                r.candidates
                    .iter()
                    .all(|c| c.matching.iter().all(|m| m != op)
                        && c.steps.iter().all(|s| s.op != op)),
                "{name}"
            );
        }
        if let Some(why) = case.get("differs").and_then(toml::Value::as_str) {
            // A deliberate difference: hexe's answer is asserted above; the
            // upstream one is not produced.
            let theirs = case["cyberchef"].as_str().expect("cyberchef");
            assert!(!text.contains(theirs), "{name}: {why}");
        }
    }
}

// ---- hostile input -----------------------------------------------------------

/// Deterministic pseudo-random bytes (xorshift), no `rand` needed.
fn noise(n: usize, mut seed: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u8
        })
        .collect()
}

#[test]
fn random_bytes_stay_within_the_caps() {
    let input = noise(1 << 20, 7);
    let started = Instant::now();
    let r = run(
        &input,
        &MagicOptions {
            intensive: true,
            ..opts(MAX_DEPTH)
        },
    );
    assert!(r.nodes <= MAX_NODES && r.calls <= MAX_CALLS);
    assert!(r.candidates.len() <= MAX_CANDIDATES);
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn a_huge_input_is_examined_up_to_the_cap() {
    let input = vec![b'A'; MAX_EXAMINED + (512 << 10)];
    let r = run(&input, &opts(3));
    assert_eq!(r.examined, MAX_EXAMINED);
    assert_eq!(r.input_len, MAX_EXAMINED + (512 << 10));
    // One wording with the overlay (QA-TX17-T5).
    assert!(r
        .render(&opts(3))
        .contains("Only the first 1 MiB of 1.5 MiB was examined."));
    assert_eq!(size_text(300), "300 B");
    assert_eq!(size_text(1 << 20), "1 MiB");
    assert_eq!(size_text(1_398_104), "1.3 MiB");
}

#[test]
fn input_that_matches_many_checks_is_bounded() {
    // Digits 0 and 1 in groups match binary, decimal, octal, hex, base64,
    // base85, Bacon and A1Z26 patterns at every level.
    let unit = b"01100001 ";
    let input: Vec<u8> = unit
        .iter()
        .copied()
        .cycle()
        .take(unit.len() * 50_000)
        .collect();
    let r = run(
        &input[..input.len() - 1],
        &MagicOptions {
            intensive: true,
            ..opts(MAX_DEPTH)
        },
    );
    assert!(
        r.nodes <= MAX_NODES && r.calls <= MAX_CALLS,
        "{:?}",
        r.stopped
    );
    assert!(r.candidates.len() <= MAX_CANDIDATES);
    // Base58 decode is quadratic: on this size one call costs more than the
    // whole budget, so it is skipped and the search goes on.
    assert!(r.skipped > 0, "{:?}", r.stopped);
    assert!(r.render(&opts(5)).contains("skipped · over the budget"));
    // Nested base64 a hundred levels deep: the depth bounds it.
    let mut deep = b"x".to_vec();
    for _ in 0..12 {
        deep = enc("base64-encode", json!({}), &deep);
    }
    let r = run(&deep, &opts(MAX_DEPTH));
    assert!(r
        .candidates
        .iter()
        .all(|c| c.steps.len() <= usize::from(MAX_DEPTH)));
}

#[test]
fn a_gzip_bomb_is_capped_and_the_search_goes_on() {
    // 8 MiB of zeros compresses to a few KiB; its decode is over the inner
    // output cap and the search goes on without it.
    let zeros = vec![b'0'; 8 << 20];
    let bomb = enc("gzip-encode", json!({}), &zeros);
    let r = run(&bomb, &opts(3));
    assert!(r.calls <= MAX_CALLS);
    assert!(r.candidates.iter().any(|c| c.file_type == Some("gzip")));
    // The dropped decode is said (QA-TX17-T7).
    assert_eq!(r.over_cap, 1);
    assert!(r.render(&opts(3)).contains("1 result over 4 MiB not kept."));
}

/// QA-TX17-T6: an empty input says there is nothing to examine.
#[test]
fn an_empty_input_has_nothing_to_examine() {
    let r = run(b"", &opts(3));
    assert!(r
        .render(&opts(3))
        .starts_with("Nothing to examine: the input is empty."));
}

/// QA-TX17-T5: what could come next is named as the rows name steps.
#[test]
fn next_operations_are_named_by_title() {
    let r = run(b"48656c6c6f20776f726c64", &opts(0));
    let props = properties_text(&r.candidates[0]);
    assert!(
        props.contains("next: ") && props.contains("Hex decode"),
        "{props}"
    );
    assert!(!props.contains("hex-decode"), "{props}");
}

/// QA-TX17-T3: with Intensive on, junk XOR keys (printable to printable,
/// nothing gained) never push a real decode off the list.
#[test]
fn intensive_junk_never_evicts_a_real_decode() {
    let input = enc("decimal-encode", json!({}), &noise(300_000, 3));
    let o = MagicOptions {
        intensive: true,
        ..opts(3)
    };
    let plain = run(&input, &opts(3));
    assert_eq!(
        top(&plain),
        ["decimal-decode"],
        "{}",
        plain.render(&opts(3))
    );
    let r = run(&input, &o);
    assert_eq!(top(&r), ["decimal-decode"], "{}", r.render(&o));
    for c in &r.candidates {
        if c.steps
            .iter()
            .any(|s| s.op == "xor" || s.op == "rotate-right")
        {
            assert!(
                c.language.is_some() || c.file_type.is_some() || c.crib,
                "{}",
                r.render(&o)
            );
        }
    }
    // A readable XOR is still found at the root.
    let xored = enc("xor", json!({"key": "2a"}), TEXT);
    assert_eq!(top(&run(&xored, &o)), ["xor"]);
}

fn run_with(input: &[u8], o: &MagicOptions, limits: Limits) -> MagicReport {
    search_with(input, o, &OpCx::capped(crate::ops::MAX_OUTPUT), limits).expect("not cancelled")
}

/// QA TX-T17 #3, #4: each cap bites and the report says which, keeping
/// what was found.
#[test]
fn each_cap_stops_the_search_with_what_it_found() {
    let input = enc(
        "base64-encode",
        json!({}),
        &enc("hex-encode", json!({}), TEXT),
    );
    // The work budget: enough for the input's examination only.
    // Enough to examine the input and decode its Base64, not to examine
    // the result.
    let work = examine_work(input.len(), prepared_checks(), false)
        + 2 * Cost::linear(input.len()).work
        + 4;
    let r = run_with(&input, &opts(3), Limits { work, ..LIMITS });
    assert_eq!(r.stopped, Some(MagicStop::Budget));
    assert_eq!(r.nodes, 1);
    assert!(!r.candidates.is_empty(), "the input itself is reported");
    // The call cap.
    let r = run_with(&input, &opts(3), Limits { calls: 1, ..LIMITS });
    assert_eq!(r.stopped, Some(MagicStop::Calls));
    assert_eq!(r.calls, 1);
    assert_eq!(top(&r), ["base64-decode"]);
    // The bytes kept: the input and nothing more.
    let r = run_with(
        &input,
        &opts(3),
        Limits {
            held: input.len(),
            ..LIMITS
        },
    );
    assert_eq!(r.stopped, Some(MagicStop::Memory));
    // The node cap.
    let r = run_with(&input, &opts(3), Limits { nodes: 2, ..LIMITS });
    assert_eq!(r.stopped, Some(MagicStop::Nodes));
    // The real caps: the budget is charged for every scan, so a large input
    // that matches many checks spends it (it is not only the node cap).
    let unit = b"01100001 ";
    let big: Vec<u8> = unit
        .iter()
        .copied()
        .cycle()
        .take(unit.len() * 100_000)
        .collect();
    let r = run(
        &big[..big.len() - 1],
        &MagicOptions {
            intensive: true,
            ..opts(MAX_DEPTH)
        },
    );
    // Every scan is charged now: this input spends over half the budget
    // (it used to spend a few percent; the node cap ended every probe).
    assert!(r.work > MAGIC_WORK / 2, "{}", r.work);
}

/// QA TX-T17 #5: past the deadline the search keeps what it found.
#[test]
fn a_deadline_keeps_the_results_found_so_far() {
    let never = AtomicBool::new(false);
    let cx = OpCx {
        limit: 1 << 20,
        cancel: &never,
        deadline: Some(Instant::now() - Duration::from_secs(1)),
        memory: u64::MAX,
    };
    let r = search(b"SGVsbG8=", &opts(3), &cx).expect("a partial report");
    assert_eq!(r.stopped, Some(MagicStop::Deadline));
    assert!(r
        .render(&opts(3))
        .contains("Stopped early: the deadline passed"));
}

/// QA TX-T17 #1: the crib scan is linear (a crib that almost matches
/// everywhere used to cost input × crib length).
#[test]
fn a_hostile_crib_costs_a_linear_scan() {
    let input = vec![b'a'; MAX_EXAMINED];
    let o = MagicOptions {
        crib: format!("{}b", "a".repeat(255)),
        ..opts(3)
    };
    let started = Instant::now();
    let r = run(&input, &o);
    assert!(r.candidates.is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(contains_crib(b"xxHELLOxx", b"hello"));
    assert!(!contains_crib(b"xxHELLxx", b"hello"));
}

/// QA TX-T17 #7: the brute-force operations are plain.
#[test]
fn intensive_mode_only_builds_plain_operations() {
    for (id, args) in [
        ("xor", json!({"key": "2a"})),
        ("rotate-right", json!({"amount": 3})),
    ] {
        let spec = lookup(id).expect("registered");
        let op =
            OpDef::build(spec, &Args::parse(spec.args, &args).expect("parses")).expect("builds");
        assert_eq!(op.class(), OpClass::Plain, "{id}");
    }
}

/// QA TX-T17 #8: a result is a duplicate only when its bytes are equal, not
/// when its hash is.
#[test]
fn duplicates_are_compared_byte_for_byte() {
    let cx = OpCx::capped(1 << 20);
    let o = opts(1);
    let mut s = Search {
        cx: &cx,
        opts: &o,
        limits: LIMITS,
        crib: Vec::new(),
        work_left: MAGIC_WORK,
        nodes: 0,
        calls: 0,
        held: 0,
        seen: HashMap::new(),
        found: Vec::new(),
        stopped: None,
        skipped: 0,
        over_cap: 0,
        claims: Vec::new(),
    };
    // Another result filed under this one's hash (a collision).
    s.seen.insert(hash_of(b"abc"), vec![Arc::from(&b"xyz"[..])]);
    assert!(!s.was_seen(b"abc"));
    s.remember(&Arc::from(&b"abc"[..]));
    assert!(s.was_seen(b"abc"));
    assert_eq!(s.held, 3);
}

/// QA TX-T17 #2: crafted letter runs are not English, and the right recipe
/// still wins over a brute-force chain.
#[test]
fn degenerate_input_is_not_called_english() {
    let o = MagicOptions {
        intensive: true,
        ..opts(3)
    };
    let r = run(&vec![b'a'; 1 << 20], &o);
    assert!(
        r.candidates.iter().all(|c| c.language.is_none()),
        "{}",
        r.render(&o)
    );
    let nested = enc("hex-encode", json!({}), &enc("hex-encode", json!({}), TEXT));
    let o = MagicOptions {
        intensive: true,
        ..opts(MAX_DEPTH)
    };
    let r = run(&nested, &o);
    assert_eq!(top(&r), ["hex-decode", "hex-decode"], "{}", r.render(&o));
    assert_eq!(r.candidates[0].language.as_deref(), Some("English"));
    for c in r.candidates.iter().skip(1) {
        if c.language.is_some() {
            assert!(c.steps.iter().all(|s| s.op != "xor"), "{}", r.render(&o));
        }
    }
}

#[test]
fn a_cancelled_search_stops() {
    let cancel = AtomicBool::new(true);
    let cx = OpCx {
        limit: 1 << 20,
        cancel: &cancel,
        deadline: None,
        memory: u64::MAX,
    };
    assert_eq!(search(b"SGVsbG8=", &opts(3), &cx), Err(OpError::Cancelled));
}

#[test]
fn the_same_input_gives_the_same_report() {
    let hex = enc("hex-encode", json!({"delimiter": " "}), TEXT);
    let input = enc("base64-encode", json!({}), &hex);
    let o = MagicOptions {
        intensive: true,
        ..opts(3)
    };
    let a = run(&input, &o);
    let b = run(&input, &o);
    assert_eq!(a, b);
    assert_eq!(a.render(&o), b.render(&o));
}

// ---- the operation and the profiles -----------------------------------------------

fn magic_recipe(args: Value) -> Recipe {
    let mut r = Recipe::new("m");
    r.operations.push(RecipeOp::new("magic").with_args(args));
    r
}

#[test]
fn the_operation_writes_a_report_in_the_workbench() {
    let built = magic_recipe(json!({"depth": 3}))
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let out = built
        .apply(b"WkVkV2VtUkRRbnBrU0Vwd1ltMWpQUT09")
        .expect("runs");
    let text = String::from_utf8(out).expect("text");
    assert!(
        text.contains("1. Base64 decode → Base64 decode → Base64 decode"),
        "{text}"
    );
    assert!(text.contains("test string"));
    // Never inline: the declared work is over the inline budget.
    assert!(built.run_inline(b"aGk=", &Default::default()).is_none());
}

#[test]
fn magic_is_refused_in_payloads_and_samples() {
    for profile in [Profile::Payload, Profile::Sample] {
        let errs = magic_recipe(json!({}))
            .build(OpRegistry::builtin(), profile)
            .expect_err("refused");
        assert!(
            matches!(
                errs.first(),
                RecipeError::NotAllowed {
                    what: "a Magic search",
                    ..
                }
            ),
            "{profile:?}: {errs:?}"
        );
    }
}

#[test]
fn arguments_are_checked() {
    let spec = lookup("magic").expect("registered");
    assert!((spec.build)(&json!({"depth": 9})).is_err());
    assert!((spec.build)(&json!({"crib": "x".repeat(MAX_CRIB + 1)})).is_err());
    assert!((spec.build)(&json!({"depth": 0, "intensive": true})).is_ok());
}

#[test]
fn previews_are_escaped() {
    assert_eq!(preview_text(b"a\nb\x00\xff", 10), "a\\nb\\x00\\xff");
    assert_eq!(preview_text("ü".repeat(5).as_bytes(), 3), "üüü…");
}

/// Worst-case timings (run with `--ignored --nocapture`, debug and release).
#[test]
#[ignore = "timing probe"]
fn worst_case_timings() {
    let time = |name: &str, input: &[u8], o: &MagicOptions| {
        let t = Instant::now();
        let r = run(input, o);
        eprintln!(
            "{name}: {:?} nodes {} calls {} work {} stopped {:?}",
            t.elapsed(),
            r.nodes,
            r.calls,
            r.work,
            r.stopped
        );
    };
    let crib = MagicOptions {
        crib: format!("{}b", "a".repeat(255)),
        ..opts(MAX_DEPTH)
    };
    time("crib a*1MiB", &vec![b'a'; MAX_EXAMINED], &crib);
    let unit = b"01100001 ";
    let big: Vec<u8> = unit
        .iter()
        .copied()
        .cycle()
        .take(unit.len() * 116_000)
        .collect();
    let o = MagicOptions {
        intensive: true,
        ..opts(MAX_DEPTH)
    };
    time("binary digits intensive d5", &big[..big.len() - 1], &o);
    time("random 1MiB intensive d5", &noise(1 << 20, 7), &o);
    time("a*1MiB intensive d5", &vec![b'a'; MAX_EXAMINED], &o);
    let b64: Vec<u8> = b"QUFB".iter().copied().cycle().take(MAX_EXAMINED).collect();
    time(
        "base64 1MiB intensive d5 crib",
        &b64,
        &MagicOptions {
            crib: crib.crib.clone(),
            ..o.clone()
        },
    );
}
