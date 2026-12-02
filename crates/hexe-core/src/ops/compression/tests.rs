//! Known-answer, parity, bomb and hostile-input tests of the compression
//! operations.
//!
//! Vector sources: hand-assembled streams from RFC 1950 (zlib), RFC 1951
//! (DEFLATE, stored blocks) and RFC 1952 (gzip); fixed outputs of the
//! reference tools (Python 3 `zlib`, bzip2 1.0.8, XZ Utils 5.8.1 `xz` and
//! `lzma`, the LZ4 frame format specification); CyberChef's own pairs are
//! quoted as data in `testdata/cyberchef/compression.toml`.

use proptest::prelude::*;
use serde_json::{json, Value};

use crate::ops::{lookup, ArgsError, OpError, OpRegistry, Operation};
use crate::recipe::{op_from_toml_table, Profile, Recipe, RunLimits, RunStatus};

// ---- CyberChef parity ----------------------------------------------------------

#[test]
fn cyberchef_compression_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/compression.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 13);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let mut r = Recipe::new("case");
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            r.operations.push(
                op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"),
            );
        }
        let out = r
            .build(OpRegistry::builtin(), Profile::Workbench)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .run(
                case["input"].as_str().expect("input").as_bytes(),
                &RunLimits::default(),
            );
        assert_eq!(out.status, RunStatus::Ran, "{name}");
        assert_eq!(
            String::from_utf8_lossy(&out.output),
            case["expected"].as_str().expect("expected"),
            "{name}"
        );
    }
}

// ---- helpers -----------------------------------------------------------------

fn built(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).expect("builds")
}

fn run(id: &str, input: &[u8]) -> Vec<u8> {
    built(id, json!({})).apply(input).expect("applies")
}

fn with(id: &str, args: Value, input: &[u8]) -> Result<Vec<u8>, OpError> {
    built(id, args).apply(input)
}

fn within(id: &str, args: Value, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
    built(id, args).apply_within(input, limit)
}

fn refused(id: &str, args: Value) -> ArgsError {
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

fn unhex(s: &str) -> Vec<u8> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

/// `len` bytes that do not compress (a multiplicative hash of the index).
fn noise(len: u32) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A decompression bomb check: `bomb` is small, decodes to `len` bytes,
/// fails cleanly one byte under that and works at exactly it.
fn bomb(id: &str, args: Value, bomb: &[u8], len: usize) {
    assert!(bomb.len() <= 1024, "{id}: the bomb is {} bytes", bomb.len());
    assert_eq!(
        within(id, args.clone(), bomb, len - 1),
        Err(OpError::OutputTooLarge { limit: len - 1 }),
        "{id}"
    );
    assert_eq!(
        within(id, args, bomb, len).map(|v| v.len()),
        Ok(len),
        "{id}"
    );
}

// ---- gzip-decode / deflate-decode (existing) -----------------------------------

/// A final stored block holding `hi`: BFINAL=1/BTYPE=00, LEN=2, NLEN=!2.
const STORED_HI: [u8; 7] = [0x01, 0x02, 0x00, 0xfd, 0xff, b'h', b'i'];

#[test]
fn deflate_raw_stored_block() {
    assert_eq!(run("deflate-decode", &STORED_HI), b"hi");
}

#[test]
fn deflate_zlib_wrapped_stored_block() {
    // CMF/FLG 78 01, the block, Adler-32("hi") = 0x013b00d2.
    let mut z = vec![0x78, 0x01];
    z.extend_from_slice(&STORED_HI);
    z.extend_from_slice(&[0x01, 0x3b, 0x00, 0xd2]);
    assert_eq!(run("deflate-decode", &z), b"hi");
}

#[test]
fn gzip_empty_member() {
    // Header (deflate, no flags, mtime 0, OS 3), an empty fixed block
    // (03 00), CRC-32 0, ISIZE 0.
    let gz = [
        0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0x03, 0x03, 0x00, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(run("gzip-decode", &gz), b"");
}

#[test]
fn gzip_round_trip_with_the_reference_encoder() {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(b"hexe hexe hexe").expect("in memory");
    let gz = enc.finish().expect("in memory");
    assert_eq!(run("gzip-decode", &gz), b"hexe hexe hexe");
}

#[test]
fn gzip_decode_reads_the_gzip_tool_output() {
    // `printf 'hexe hexe hexe' | gzip -n` (gzip 1.13).
    let gz = unhex("1f8b0800000000000003cb48ad4855c8801100f95d04620e000000");
    assert_eq!(run("gzip-decode", &gz), b"hexe hexe hexe");
}

// ---- gzip-encode ------------------------------------------------------------------

/// RFC 1952 §2.3 assembled by hand: the header (CM 8, no flags, MTIME 0,
/// XFL 0, OS 255), one final stored block holding `hi` (RFC 1951 §3.2.4),
/// CRC-32("hi") = 0xd8932aac (Python `zlib.crc32`), ISIZE 2.
#[test]
fn gzip_encode_stored_is_the_rfc_1952_member() {
    let out = with("gzip-encode", json!({ "level": "none" }), b"hi").expect("applies");
    assert_eq!(
        hex(&out),
        "1f8b08000000000000ff010200fdff6869ac2a93d802000000"
    );
}

#[test]
fn gzip_encode_header_fields_follow_rfc_1952() {
    let out = with(
        "gzip-encode",
        json!({ "filename": "file.txt", "comment": "a comment", "mtime": 1_000_000_000 }),
        b"The quick brown fox jumped over the slow dog",
    )
    .expect("applies");
    // FLG = FNAME | FCOMMENT; MTIME LE; XFL 0; OS 255; the two fields.
    let mut want = vec![0x1f, 0x8b, 8, 0x18, 0x00, 0xca, 0x9a, 0x3b, 0, 0xff];
    want.extend_from_slice(b"file.txt\0a comment\0");
    assert_eq!(&out[..want.len()], want.as_slice());
    // CRC-32 of the input (Python `zlib.crc32`) and ISIZE 44 close it.
    assert_eq!(hex(&out[out.len() - 8..]), "509cbf8c2c000000");
    assert_eq!(
        run("gzip-decode", &out),
        b"The quick brown fox jumped over the slow dog"
    );
}

#[test]
fn gzip_encode_header_crc_is_the_low_half_of_the_header_crc32() {
    let out = with(
        "gzip-encode",
        json!({ "header_crc": true, "comment": "test", "level": "none" }),
        b"",
    )
    .expect("applies");
    // 1f8b0812 00000000 00ff "test\0": CRC-32 of those 15 bytes is
    // 0x48d8ab3d (Python `zlib.crc32`), so FHCRC is 3d ab.
    assert_eq!(hex(&out[..17]), "1f8b08120000000000ff74657374003dab");
    // flate2's reader checks the header CRC: a wrong one is refused.
    assert_eq!(run("gzip-decode", &out), b"");
    let mut bad = out.clone();
    bad[15] ^= 1;
    assert!(with("gzip-decode", json!({}), &bad).is_err());
}

/// CyberChef's `Gzip.mjs` cases drop the 10-byte fixed header and compare
/// the rest; the zero-terminated name and comment come first in hexe too
/// (the DEFLATE body after them is flate2's, not zlib.js's: not compared).
#[test]
fn gzip_encode_cyberchef_header_layout() {
    let input = b"The quick brown fox jumped over the slow dog";
    for (args, fields, flags) in [
        (json!({}), "", 0x00),
        (json!({ "filename": "comment" }), "636f6d6d656e7400", 0x08),
        (json!({ "comment": "comment" }), "636f6d6d656e7400", 0x10),
        (
            json!({ "filename": "filename", "comment": "comment" }),
            "66696c656e616d6500636f6d6d656e7400",
            0x18,
        ),
    ] {
        let out = with("gzip-encode", args, input).expect("applies");
        assert_eq!(out[3], flags);
        assert!(hex(&out[10..]).starts_with(fields), "{fields}");
        assert_eq!(run("gzip-decode", &out), input);
    }
}

#[test]
fn gzip_encode_refuses_header_text_it_cannot_store() {
    assert_eq!(
        refused("gzip-encode", json!({ "filename": "€" })).key(),
        Some("filename")
    );
    assert_eq!(
        refused("gzip-encode", json!({ "comment": "a\u{0}b" })).key(),
        Some("comment")
    );
    // ISO 8859-1 is fine: é is one byte, E9.
    let out = with("gzip-encode", json!({ "filename": "é" }), b"").expect("applies");
    assert_eq!(&out[10..12], &[0xe9, 0]);
}

#[test]
fn gzip_encode_is_deterministic_and_never_reads_the_clock() {
    let a = run("gzip-encode", b"same input");
    let b = run("gzip-encode", b"same input");
    assert_eq!(a, b);
    assert_eq!(&a[4..8], &[0, 0, 0, 0]);
}

// ---- zlib-encode / deflate-encode ---------------------------------------------------

/// RFC 1950: CMF 78 (deflate, 32 KiB window), FLG 01 (level 0, FCHECK);
/// the stored block; Adler-32("hi") = 0x013b00d2 (Python `zlib.adler32`).
#[test]
fn zlib_encode_stored_is_the_rfc_1950_stream() {
    let out = with("zlib-encode", json!({ "level": "none" }), b"hi").expect("applies");
    assert_eq!(hex(&out), "7801010200fdff6869013b00d2");
}

/// `zlib.compress(b"hello")` in Python 3 (zlib level 6): flate2 at the
/// default level writes the same bytes for this input (a fixed-Huffman
/// block either way).
#[test]
fn zlib_encode_matches_the_reference_frame() {
    let out = run("zlib-encode", b"hello");
    assert_eq!(hex(&out), ZLIB_HELLO);
}

#[test]
fn deflate_encode_stored_is_the_rfc_1951_block() {
    let out = with("deflate-encode", json!({ "level": "none" }), b"hi").expect("applies");
    assert_eq!(out, STORED_HI);
}

#[test]
fn compressors_stop_at_the_cap() {
    let input = b"incompressible? no, but long enough to pass a small cap".repeat(4);
    for id in ["gzip-encode", "zlib-encode", "deflate-encode"] {
        let full = run(id, &input);
        assert_eq!(
            within(id, json!({}), &input, full.len()),
            Ok(full.clone()),
            "{id}"
        );
        assert_eq!(
            within(id, json!({}), &input, full.len() - 1),
            Err(OpError::OutputTooLarge {
                limit: full.len() - 1
            }),
            "{id}"
        );
    }
}

proptest! {
    #[test]
    fn flate_compressors_round_trip(
        input in prop::collection::vec(any::<u8>(), 0..2000),
        stored: bool,
    ) {
        let args = json!({ "level": if stored { "none" } else { "dynamic" } });
        let gz = with("gzip-encode", args.clone(), &input).expect("applies");
        prop_assert_eq!(run("gzip-decode", &gz), input.clone());
        let z = with("zlib-encode", args.clone(), &input).expect("applies");
        prop_assert_eq!(run("zlib-decode", &z), input.clone());
        prop_assert_eq!(run("deflate-decode", &z), input.clone());
        let raw = with("deflate-encode", args, &input).expect("applies");
        prop_assert_eq!(run("deflate-decode", &raw), input);
    }
}

// ---- zlib-decode ----------------------------------------------------------------------

/// `zlib.compress(b"hello")`, Python 3.
const ZLIB_HELLO: &str = "789ccb48cdc9c90700062c0215";

#[test]
fn zlib_decode_reads_the_reference_stream() {
    assert_eq!(run("zlib-decode", &unhex(ZLIB_HELLO)), b"hello");
}

#[test]
fn zlib_decode_checks_adler_only_when_asked_like_cyberchef() {
    let good = unhex(ZLIB_HELLO);
    let mut wrong = good.clone();
    *wrong.last_mut().expect("trailer") ^= 1;
    let missing = &good[..good.len() - 4];
    // zlib.js without `verify` never reads the trailer.
    assert_eq!(run("zlib-decode", &wrong), b"hello");
    assert_eq!(run("zlib-decode", missing), b"hello");
    let verify = json!({ "verify": true });
    assert_eq!(
        with("zlib-decode", verify.clone(), &good),
        Ok(b"hello".to_vec())
    );
    assert!(with("zlib-decode", verify.clone(), &wrong).is_err());
    assert!(with("zlib-decode", verify, missing).is_err());
}

#[test]
fn zlib_decode_start_index_skips_a_prefix() {
    let mut data = b"junk".to_vec();
    data.extend(unhex(ZLIB_HELLO));
    assert_eq!(
        with("zlib-decode", json!({ "start_index": 4 }), &data),
        Ok(b"hello".to_vec())
    );
    assert!(matches!(
        with("zlib-decode", json!({ "start_index": 99 }), &data),
        Err(OpError::Invalid { offset: 17, .. })
    ));
}

#[test]
fn zlib_decode_is_zlib_only() {
    // A raw DEFLATE block has no zlib header: refused here, inflated by
    // `deflate-decode` (zlib, else raw).
    assert!(matches!(
        with("zlib-decode", json!({}), &STORED_HI),
        Err(OpError::Invalid { offset: 0, .. })
    ));
    assert_eq!(run("deflate-decode", &STORED_HI), b"hi");
    // FDICT set (78 BB passes FCHECK): refused, as zlib.js does.
    assert!(with("zlib-decode", json!({}), &[0x78, 0xbb, 0, 0, 0, 0]).is_err());
    assert!(with("zlib-decode", json!({}), &[0x78]).is_err());
    assert!(with("zlib-decode", json!({}), b"").is_err());
}

#[test]
fn zlib_inflate_keeps_its_meaning_and_old_recipes_still_load() {
    use crate::ops::resolve_builtin;
    // TX-T2R regression: the name keeps meaning `deflate-decode`; the
    // strict zlib-only operation has a name of its own.
    assert_eq!(
        resolve_builtin("Zlib Inflate").map(|s| s.id),
        Some("deflate-decode")
    );
    assert_eq!(
        resolve_builtin("Zlib Inflate (strict)").map(|s| s.id),
        Some("zlib-decode")
    );
    // A hand-written recipe naming it decodes exactly as before: raw
    // deflate too, where `zlib-decode` would refuse it.
    let named =
        Recipe::from_toml(b"id = \"old\"\n\n[[steps]]\nop = \"Zlib Inflate\"\n").expect("loads");
    assert_eq!(named.operations[0].op, "deflate-decode");
    let out = named
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds")
        .run(&STORED_HI, &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"hi");
    assert_eq!(
        resolve_builtin("Raw Inflate").map(|s| s.id),
        Some("deflate-decode")
    );
    // A saved recipe stores the id, which is unchanged, and behaves as before.
    let r =
        Recipe::from_toml(b"id = \"old\"\n\n[[steps]]\nop = \"deflate-decode\"\n").expect("loads");
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds")
        .run(&STORED_HI, &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"hi");
}

#[test]
fn zlib_decode_fails_on_a_truncated_body() {
    let z = run(
        "zlib-encode",
        &b"some text that compresses some text".repeat(20),
    );
    for cut in [3, z.len() / 2, z.len() - 5] {
        assert!(
            with("zlib-decode", json!({}), &z[..cut]).is_err(),
            "cut {cut}"
        );
    }
}

#[test]
fn inflaters_stop_a_bomb_at_the_cap() {
    let zeros = vec![0u8; 300_000];
    let z = run("zlib-encode", &zeros);
    bomb("zlib-decode", json!({}), &z, zeros.len());
    bomb("zlib-decode", json!({ "verify": true }), &z, zeros.len());
    bomb(
        "deflate-decode",
        json!({}),
        &run("deflate-encode", &zeros),
        zeros.len(),
    );
    bomb(
        "gzip-decode",
        json!({}),
        &run("gzip-encode", &zeros),
        zeros.len(),
    );
}

// ---- bzip2-decode ------------------------------------------------------------------------

/// `printf '' | bzip2` (bzip2 1.0.8): the header and the end-of-stream
/// marker with a combined CRC of 0.
const BZIP2_EMPTY: &str = "425a683917724538509000000000";

/// `head -c 2097152 /dev/zero | bzip2 -9` (bzip2 1.0.8): 48 bytes that
/// expand to 2 MiB.
const BZIP2_BOMB: &str = "425a68393141592653597ee191b10010106000c00000040008200030cc0529a6\
                          04036208078bb9229c28483f70c8d880";

#[test]
fn bzip2_decode_reads_the_bzip2_tool_output() {
    assert_eq!(run("bzip2-decode", &unhex(BZIP2_EMPTY)), b"");
    let zeros = run("bzip2-decode", &unhex(BZIP2_BOMB));
    assert_eq!(zeros.len(), 2 << 20);
    assert!(zeros.iter().all(|&b| b == 0));
}

#[test]
fn bzip2_decode_stops_a_bomb_at_the_cap() {
    bomb("bzip2-decode", json!({}), &unhex(BZIP2_BOMB), 2 << 20);
}

#[test]
fn bzip2_decode_refuses_empty_truncated_and_corrupt_streams() {
    assert!(with("bzip2-decode", json!({}), b"").is_err());
    let good = unhex(BZIP2_BOMB);
    for cut in 1..good.len() {
        assert!(
            within("bzip2-decode", json!({}), &good[..cut], 4 << 20).is_err(),
            "cut {cut}"
        );
    }
    // A flipped bit in the block CRC.
    let mut bad = good.clone();
    bad[12] ^= 1;
    assert!(within("bzip2-decode", json!({}), &bad, 4 << 20).is_err());
    assert!(with("bzip2-decode", json!({}), b"BZh0").is_err());
    assert!(with("bzip2-decode", json!({}), b"not bzip2 at all").is_err());
}

/// `bytes(range(256)) * 1200` through Python's `bz2.compress(d, 1)`: four
/// blocks, so the stream CRC combines four block CRCs.
const BZIP2_FOUR_BLOCKS: &[u8] = include_bytes!("testdata/cycle-300k-1.bz2");

#[test]
fn bzip2_decode_checks_the_stream_crc() {
    // TX-T2R regression: bzip2-rs skips the stream CRC; a bit flipped in it
    // (the last 2-5 bytes) used to decode as whole. Python's bz2 rejects it.
    let want: Vec<u8> = (0..1200).flat_map(|_| 0..=255u8).collect();
    for good in [unhex(BZIP2_BOMB), BZIP2_FOUR_BLOCKS.to_vec()] {
        let whole = within("bzip2-decode", json!({}), &good, 4 << 20).expect("decodes");
        if good.len() > 100 {
            assert_eq!(whole, want);
        }
        let n = good.len();
        for at in n - 5..n - 1 {
            let mut bad = good.clone();
            bad[at] ^= 0x10;
            let e = within("bzip2-decode", json!({}), &bad, 4 << 20).expect_err("refused");
            // Bytes n-4..n-2 hold only stream-CRC bits (at most 7 bits of
            // padding follow it); byte n-5 may hold the marker's last bits.
            if at > n - 5 {
                assert!(
                    e.to_string().contains("stream CRC does not match"),
                    "byte {at}: {e}"
                );
            }
        }
    }
    // An empty stream's CRC is 0; a non-zero one is refused.
    let mut empty = unhex(BZIP2_EMPTY);
    let last = empty.len() - 1;
    empty[last] ^= 1;
    assert!(with("bzip2-decode", json!({}), &empty).is_err());
}

#[test]
fn bzip2_decode_reads_the_first_stream_only() {
    let mut two = unhex(BZIP2_EMPTY);
    two.extend(unhex(BZIP2_EMPTY));
    two.extend_from_slice(b"trailing");
    assert_eq!(with("bzip2-decode", json!({}), &two), Ok(Vec::new()));
}

proptest! {
    #[test]
    fn bzip2_decode_never_panics(
        tail in prop::collection::vec(any::<u8>(), 0..400),
        level in 1u8..=9,
        mutate in prop::collection::vec((0usize..48, any::<u8>()), 0..4),
    ) {
        // Garbage after a valid header reaches the block decoder.
        let mut data = vec![b'B', b'Z', b'h', b'0' + level];
        data.extend(&tail);
        let _ = within("bzip2-decode", json!({}), &data, 1 << 16);
        // A real stream with a few bytes changed.
        let mut real = unhex(BZIP2_BOMB);
        for (i, b) in mutate {
            real[i] = b;
        }
        let r = within("bzip2-decode", json!({}), &real, 1 << 16);
        prop_assert!(r.is_err() || r.as_ref().is_ok_and(|v| v.len() <= 1 << 16));
    }
}

// ---- lzma-encode / lzma-decode ----------------------------------------------------------

/// `echo -n "The cat sat on the mat." | lzma -z -6` (quoted in CyberChef's
/// `Compress.mjs`; an 8 MiB dictionary, unknown size, end marker).
const LZMA_CAT: &str =
    "5d00008000ffffffffffffffff002a1a08a202b1a4b814b912c94c4152e1641907d3fd8cd903ffff4fec0000";

/// `head -c 2097152 /dev/zero | lzma -6` and `| xz -6` (XZ Utils 5.8.1).
const LZMA_BOMB: &[u8] = include_bytes!("testdata/zeros-2mib.lzma");
const XZ_BOMB: &[u8] = include_bytes!("testdata/zeros-2mib.xz");

fn xz() -> Value {
    json!({ "format": "xz" })
}

#[test]
fn lzma_decode_reads_the_lzma_tool_output() {
    assert_eq!(
        run("lzma-decode", &unhex(LZMA_CAT)),
        b"The cat sat on the mat."
    );
    let zeros = run("lzma-decode", LZMA_BOMB);
    assert_eq!(zeros.len(), 2 << 20);
    assert!(zeros.iter().all(|&b| b == 0));
}

#[test]
fn lzma_decode_reads_the_xz_tool_output() {
    // `printf 'The cat sat on the mat.' | xz -6` (an uncompressed LZMA2
    // chunk) and `'hexe ' × 100 | xz -6` (a compressed one), XZ Utils 5.8.1.
    assert_eq!(
        with("lzma-decode", xz(), include_bytes!("testdata/cat.xz")),
        Ok(b"The cat sat on the mat.".to_vec())
    );
    assert_eq!(
        with("lzma-decode", xz(), include_bytes!("testdata/hexe100.xz")),
        Ok(b"hexe ".repeat(100))
    );
    // Concatenated streams and stream padding (four zero bytes) are read.
    let mut two = include_bytes!("testdata/cat.xz").to_vec();
    two.extend_from_slice(&[0; 4]);
    two.extend_from_slice(include_bytes!("testdata/cat.xz"));
    assert_eq!(
        with("lzma-decode", xz(), &two),
        Ok(b"The cat sat on the mat.".repeat(2))
    );
}

#[test]
fn lzma_decode_stops_a_bomb_at_the_cap() {
    bomb("lzma-decode", json!({}), LZMA_BOMB, 2 << 20);
    bomb("lzma-decode", xz(), XZ_BOMB, 2 << 20);
}

#[test]
fn lzma_decode_refuses_a_dictionary_over_the_memory_limit_before_allocating() {
    // A .lzma header asking for a 1 GiB dictionary.
    let mut huge = vec![0x5d, 0x00, 0x00, 0x00, 0x40];
    huge.extend_from_slice(&[0xff; 8]);
    huge.extend_from_slice(&[0; 32]);
    let e = with("lzma-decode", json!({}), &huge).expect_err("refused");
    assert_eq!(
        e.to_string(),
        "decompression failed: lzma: the stream's dictionary needs more than the 256 MiB one call may use here"
    );
    // 256 MiB of dictionary plus the tables is over the workbench's 256 MiB.
    let mut cat = unhex(LZMA_CAT);
    cat[1..5].copy_from_slice(&0x1000_0000u32.to_le_bytes());
    assert!(with("lzma-decode", json!({}), &cat).is_err());
    // 240 MiB is accepted, and costs nothing up front: the window only
    // grows with the decoded data.
    cat[1..5].copy_from_slice(&0x0f00_0000u32.to_le_bytes());
    assert_eq!(
        with("lzma-decode", json!({}), &cat),
        Ok(b"The cat sat on the mat.".to_vec())
    );
}

#[test]
fn lzma_decode_reads_preset_9_streams() {
    // `printf 'The cat sat on the mat.' | lzma -9` and `| xz -9` (XZ Utils
    // 5.8.1): a 64 MiB dictionary in the header.
    let lzma9 = include_bytes!("testdata/cat-9.lzma");
    assert_eq!(&lzma9[1..5], &(64u32 << 20).to_le_bytes());
    assert_eq!(run("lzma-decode", lzma9), b"The cat sat on the mat.");
    assert_eq!(
        with("lzma-decode", xz(), include_bytes!("testdata/cat-9.xz")),
        Ok(b"The cat sat on the mat.".to_vec())
    );
}

/// `recipe` (one `lzma-decode` step with `args`) run on `input` in `profile`.
fn lzma_in(profile: Profile, args: Value, input: &[u8]) -> crate::recipe::RunOutput {
    let mut r = Recipe::new("t");
    let mut op = crate::recipe::RecipeOp::new("lzma-decode");
    op.args = args.as_object().cloned().unwrap_or_default();
    r.operations.push(op);
    r.build(OpRegistry::builtin(), profile)
        .expect("builds in every profile")
        .run(input, &RunLimits::default())
}

#[test]
fn lzma_decode_declares_its_tables_and_runs_in_a_payload_recipe() {
    // The probability tables at their largest, the input buffer and the
    // drain buffer: within a payload call's 8 MiB, so it builds there.
    let decode = built("lzma-decode", json!({}));
    assert_eq!(decode.cost(0).memory, (6 << 20) + (256 << 10) + (64 << 10));
    // What `lzma-encode` writes for a small input (a 4 KiB dictionary)
    // decodes in a payload run.
    let small = run("lzma-encode", b"The cat sat on the mat.");
    let out = lzma_in(Profile::Payload, json!({}), &small);
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"The cat sat on the mat.");
}

#[test]
fn lzma_decode_is_held_to_the_profiles_memory_budget() {
    // TX-INT2 regression: the decoder may allocate its header's dictionary,
    // so its memory limit is the call's budget, not the workbench's 256 MiB.
    // `lzma -6` names an 8 MiB dictionary: over a payload call's 8 MiB (with
    // the tables), within a sample call's 64 MiB and the workbench's.
    let cat = unhex(LZMA_CAT);
    assert_eq!(&cat[1..5], &(8u32 << 20).to_le_bytes());
    let out = lzma_in(Profile::Payload, json!({}), &cat);
    let RunStatus::Failed { error, .. } = out.status else {
        panic!("refused in a payload run: {:?}", out.status);
    };
    assert_eq!(
        error.to_string(),
        "decompression failed: lzma: the stream's dictionary needs more than the 8 MiB one call may use here"
    );
    for profile in [Profile::Sample, Profile::Workbench] {
        let out = lzma_in(profile, json!({}), &cat);
        assert_eq!(out.status, RunStatus::Ran, "{profile:?}");
        assert_eq!(out.output, b"The cat sat on the mat.");
    }
    // .xz: the 64 MiB dictionary of `xz -9` is over a sample call's budget,
    // and refused in the same words; the workbench reads it.
    let xz9 = include_bytes!("testdata/cat-9.xz");
    let out = lzma_in(Profile::Sample, xz(), xz9);
    let RunStatus::Failed { error, .. } = out.status else {
        panic!("refused in a sample run: {:?}", out.status);
    };
    assert!(
        error
            .to_string()
            .ends_with("needs more than the 64 MiB one call may use here"),
        "{error}"
    );
    assert_eq!(
        lzma_in(Profile::Workbench, xz(), xz9).status,
        RunStatus::Ran
    );
}

#[test]
fn lzma_decode_refuses_truncated_and_empty_streams() {
    assert!(with("lzma-decode", json!({}), b"").is_err());
    assert!(with("lzma-decode", xz(), b"").is_err());
    let cat = unhex(LZMA_CAT);
    for cut in 1..cat.len() {
        assert!(
            with("lzma-decode", json!({}), &cat[..cut]).is_err(),
            "lzma cut {cut}"
        );
    }
    let cat = include_bytes!("testdata/hexe100.xz");
    for cut in 1..cat.len() {
        assert!(
            with("lzma-decode", xz(), &cat[..cut]).is_err(),
            "xz cut {cut}"
        );
    }
    // Garbage after an .xz stream is an error (as `xz -d`).
    let mut tail = cat.to_vec();
    tail.extend_from_slice(b"junk");
    assert!(with("lzma-decode", xz(), &tail).is_err());
}

#[test]
fn lzma_encode_round_trips_and_shrinks_the_dictionary() {
    for format in ["lzma", "xz"] {
        for level in 0..=9 {
            let args = json!({ "format": format, "level": level });
            let out = with("lzma-encode", args, b"The cat sat on the mat.").expect("applies");
            assert_eq!(
                with("lzma-decode", json!({ "format": format }), &out),
                Ok(b"The cat sat on the mat.".to_vec()),
                "{format} {level}"
            );
        }
    }
    // .lzma as `lzma` writes it: props 5d, the dictionary cut to 4 KiB,
    // unknown size, and an end marker.
    let out = run("lzma-encode", b"The cat sat on the mat.");
    assert_eq!(hex(&out[..13]), "5d00100000ffffffffffffffff");
    // An .xz stream starts with the magic and ends with "YZ".
    let out = with("lzma-encode", xz(), b"abc").expect("applies");
    assert_eq!(&out[..6], b"\xfd7zXZ\0");
    assert_eq!(&out[out.len() - 2..], b"YZ");
}

#[test]
fn lzma_encode_declares_memory_that_grows_with_the_input_and_the_preset() {
    let small = built("lzma-encode", json!({})).cost(0);
    let big = built("lzma-encode", json!({})).cost(4 << 20);
    let best = built("lzma-encode", json!({ "level": 9 })).cost(64 << 20);
    // A 4 KiB dictionary; the encoder's buffers are about 1.3 MiB.
    assert!(small.memory < (2 << 20), "{small:?}");
    assert!(
        big.memory > (4 << 20) && big.memory < best.memory,
        "{big:?}"
    );
    assert!(big.work > small.work);
}

#[test]
fn lzma_encode_stops_at_the_cap() {
    let input = noise(4000);
    for format in ["lzma", "xz"] {
        let full = with("lzma-encode", json!({ "format": format }), &input).expect("applies");
        assert_eq!(
            within(
                "lzma-encode",
                json!({ "format": format }),
                &input,
                full.len()
            ),
            Ok(full.clone())
        );
        assert_eq!(
            within(
                "lzma-encode",
                json!({ "format": format }),
                &input,
                full.len() - 1
            ),
            Err(OpError::OutputTooLarge {
                limit: full.len() - 1
            })
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn lzma_round_trips(
        input in prop::collection::vec(any::<u8>(), 0..1500),
        xz_format: bool,
        level in 0i64..=9,
    ) {
        let format = if xz_format { "xz" } else { "lzma" };
        let out = with("lzma-encode", json!({ "format": format, "level": level }), &input)
            .expect("applies");
        prop_assert_eq!(with("lzma-decode", json!({ "format": format }), &out), Ok(input));
    }

    #[test]
    fn lzma_decode_never_panics(
        tail in prop::collection::vec(any::<u8>(), 0..400),
        props in any::<u8>(),
        dict in any::<u32>(),
        mutate in prop::collection::vec((0usize..385, any::<u8>()), 1..4),
    ) {
        // Arbitrary header fields and body.
        let mut data = vec![props];
        data.extend_from_slice(&dict.to_le_bytes());
        data.extend_from_slice(&[0xff; 8]);
        data.extend(&tail);
        let _ = within("lzma-decode", json!({}), &data, 1 << 16);
        let _ = within("lzma-decode", xz(), &tail, 1 << 16);
        // Real streams with a few bytes changed.
        for (fixture, args) in [(LZMA_BOMB, json!({})), (XZ_BOMB, xz())] {
            let mut real = fixture.to_vec();
            for &(i, b) in &mutate {
                if let Some(x) = real.get_mut(i) {
                    *x = b;
                }
            }
            let r = within("lzma-decode", args, &real, 1 << 16);
            prop_assert!(r.is_err() || r.as_ref().is_ok_and(|v| v.len() <= 1 << 16));
        }
    }
}

// ---- lz4-encode / lz4-decode ------------------------------------------------------------

/// CyberChef's `Compress.mjs` "LZ4 Compress" pair (lz4js): magic, FLG 40,
/// BD 70 (4 MiB blocks), HC DF, one stored 23-byte block, the end mark.
const LZ4_CAT: &str =
    "04224d184070df170000805468652063617420736174206f6e20746865206d61742e00000000";

/// The empty input as the reference `lz4` tool frames it (lz4_Frame_format.md
/// §"General Structure"): FLG 64 (version 01, independent blocks, content
/// checksum), BD 40 (64 KiB), HC A7, the end mark, and XXH32("") =
/// 0x02CC5D05 as the content checksum.
const LZ4_EMPTY: &str = "04224d186440a700000000055dcc02";

#[test]
fn lz4_encode_writes_cyberchefs_frame() {
    assert_eq!(hex(&run("lz4-encode", b"The cat sat on the mat.")), LZ4_CAT);
}

#[test]
fn lz4_decode_reads_reference_frames() {
    assert_eq!(
        run("lz4-decode", &unhex(LZ4_CAT)),
        b"The cat sat on the mat."
    );
    assert_eq!(run("lz4-decode", &unhex(LZ4_EMPTY)), b"");
    // The content checksum is checked.
    let mut bad = unhex(LZ4_EMPTY);
    *bad.last_mut().expect("checksum") ^= 1;
    assert!(with("lz4-decode", json!({}), &bad).is_err());
    // So is the header checksum.
    let mut bad = unhex(LZ4_CAT);
    bad[6] ^= 1;
    assert!(with("lz4-decode", json!({}), &bad).is_err());
}

#[test]
fn lz4_decode_reads_frames_one_after_another() {
    let mut two = unhex(LZ4_CAT);
    two.extend(unhex(LZ4_EMPTY));
    two.extend(unhex(LZ4_CAT));
    assert_eq!(
        with("lz4-decode", json!({}), &two),
        Ok(b"The cat sat on the mat.".repeat(2))
    );
    let mut tail = unhex(LZ4_CAT);
    tail.extend_from_slice(b"junk and more");
    assert!(with("lz4-decode", json!({}), &tail).is_err());
    // A known leniency of lz4_flex: exactly four trailing bytes are read as
    // a magic number followed by the end of input, and so ignored.
    let mut four = unhex(LZ4_CAT);
    four.extend_from_slice(b"junk");
    assert_eq!(
        with("lz4-decode", json!({}), &four),
        Ok(b"The cat sat on the mat.".to_vec())
    );
}

#[test]
fn lz4_decode_refuses_empty_and_truncated_frames() {
    assert!(with("lz4-decode", json!({}), b"").is_err());
    let text = b"hexe ".repeat(200);
    // Magic + descriptor (7), one compressed block (4 + n), end mark (4).
    let frame = run("lz4-encode", &text);
    let block_end = frame.len() - 4;
    for cut in 1..frame.len() {
        let r = with("lz4-decode", json!({}), &frame[..cut]);
        match cut {
            // Inside the magic number.
            1..=3 => assert!(r.is_err(), "cut {cut}"),
            // lz4_flex reads a frame that stops between blocks (or inside
            // the next block's size field, or right after the magic) as
            // ended: the bytes so far, here none.
            4 | 7..=10 => assert_eq!(r, Ok(Vec::new()), "cut {cut}"),
            // Inside the descriptor, or inside the block's data.
            5 | 6 => assert!(r.is_err(), "cut {cut}"),
            c if c < block_end => assert!(r.is_err(), "cut {cut}"),
            // The block is whole; the end mark is missing or cut.
            _ => assert_eq!(r, Ok(text.clone()), "cut {cut}"),
        }
    }
}

#[test]
fn lz4_decode_errors_are_plain_words() {
    // TX-T2R regression: lz4_flex's `Display` prints `Debug` text.
    let frame = run("lz4-encode", b"hexe hexe hexe");
    let msg = |input: &[u8]| {
        with("lz4-decode", json!({}), input)
            .expect_err("refused")
            .to_string()
    };
    assert_eq!(
        msg(b"not a frame at all"),
        "decompression failed: lz4: not an LZ4 frame (wrong magic number)"
    );
    let mut bad = frame.clone();
    bad[6] ^= 0xff;
    assert_eq!(
        msg(&bad),
        "decompression failed: lz4: the frame header checksum does not match"
    );
    let mut reserved = frame;
    reserved[4] |= 0x02;
    let m = msg(&reserved);
    assert!(!m.contains('{') && !m.contains("Error"), "{m}");
}

#[test]
fn lz4_decode_stops_a_bomb_at_the_cap() {
    let zeros = vec![0u8; 200_000];
    bomb(
        "lz4-decode",
        json!({}),
        &run("lz4-encode", &zeros),
        zeros.len(),
    );
}

#[test]
fn lz4_memory_follows_the_input_up_to_the_block_size() {
    let enc = built("lz4-encode", json!({}));
    let small = built("lz4-encode", json!({ "block_size": "64kib" }));
    // Nothing but the fixed state (and a block trailer's 16 bytes) for no
    // input; whole blocks for a large one.
    assert_eq!(enc.cost(0).memory, (128 << 10) + 16);
    assert!(enc.cost(64 << 20).memory > (12 << 20));
    assert!(small.cost(64 << 20).memory < (1 << 20));
    let dec = built("lz4-decode", json!({}));
    assert_eq!(dec.cost(0).memory, (128 << 10) + (64 << 10));
    // TX-INT2 regression: a few bytes of header make the decoder hold whole
    // blocks, so any input declares the worst case.
    for n in [11, 1024, 1 << 20] {
        assert_eq!(
            dec.cost(n).memory,
            (16 << 20) + (128 << 10) + (64 << 10),
            "{n}"
        );
    }
    // The BD byte says which block size was used.
    for (size, bd) in [
        ("64kib", 0x40),
        ("256kib", 0x50),
        ("1mib", 0x60),
        ("4mib", 0x70),
    ] {
        let out = with("lz4-encode", json!({ "block_size": size }), b"x").expect("applies");
        assert_eq!(out[5], bd, "{size}");
    }
}

#[test]
fn lz4_decode_is_refused_by_a_payload_call_and_runs_in_a_sample() {
    // TX-INT2 regression: the worst case (16 MiB) is over a payload call's
    // 8 MiB, so a scanner payload never decodes LZ4; a sample run does.
    let frame = run("lz4-encode", b"The cat sat on the mat.");
    let mut r = Recipe::new("t");
    r.operations
        .push(crate::recipe::RecipeOp::new("lz4-decode"));
    let payload = r
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds: the call is refused")
        .run(&frame, &RunLimits::default());
    let RunStatus::Failed { error, .. } = payload.status else {
        panic!("refused in a payload run: {:?}", payload.status);
    };
    assert!(
        matches!(error, OpError::Cost { what: "memory", .. }),
        "{error:?}"
    );
    // TX-T2R regression: sizes, not raw byte counts.
    assert_eq!(
        error.to_string(),
        "memory: 16.2 MiB is over the budget of 8 MiB"
    );
    let sample = r
        .build(OpRegistry::builtin(), Profile::Sample)
        .expect("builds")
        .run(&frame, &RunLimits::default());
    assert_eq!(sample.status, RunStatus::Ran);
    assert_eq!(sample.output, b"The cat sat on the mat.");
}

#[test]
fn lz4_encode_stops_at_the_cap() {
    let input = noise(3000);
    let full = run("lz4-encode", &input);
    assert_eq!(
        within("lz4-encode", json!({}), &input, full.len()),
        Ok(full.clone())
    );
    assert_eq!(
        within("lz4-encode", json!({}), &input, full.len() - 1),
        Err(OpError::OutputTooLarge {
            limit: full.len() - 1
        })
    );
}

proptest! {
    #[test]
    fn lz4_round_trips(
        input in prop::collection::vec(any::<u8>(), 0..3000),
        size in prop::sample::select(vec!["64kib", "256kib", "1mib", "4mib"]),
    ) {
        let out = with("lz4-encode", json!({ "block_size": size }), &input).expect("applies");
        prop_assert_eq!(run("lz4-decode", &out), input);
    }

    #[test]
    fn lz4_decode_never_panics(
        flg in any::<u8>(),
        bd in any::<u8>(),
        body in prop::collection::vec(any::<u8>(), 0..300),
        mutate in prop::collection::vec((0usize..40, any::<u8>()), 1..4),
    ) {
        // Arbitrary descriptor and blocks after the magic.
        let mut data = vec![0x04, 0x22, 0x4d, 0x18, flg, bd];
        data.extend(&body);
        let _ = within("lz4-decode", json!({}), &data, 1 << 16);
        // A legacy frame header and arbitrary blocks.
        let mut legacy = vec![0x02, 0x21, 0x4c, 0x18];
        legacy.extend(&body);
        let _ = within("lz4-decode", json!({}), &legacy, 1 << 16);
        // A real frame with a few bytes changed.
        let mut real = unhex(LZ4_CAT);
        for (i, b) in mutate {
            if let Some(x) = real.get_mut(i) {
                *x = b;
            }
        }
        let r = within("lz4-decode", json!({}), &real, 1 << 16);
        prop_assert!(r.is_err() || r.as_ref().is_ok_and(|v| v.len() <= 1 << 16));
    }
}

/// `n` bytes of empty gzip members (`printf '' | gzip -n`, 20 bytes each):
/// the most members an input of that size can hold.
fn empty_gzip_members(n: usize) -> Vec<u8> {
    const EMPTY: [u8; 20] = [
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x03, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    EMPTY.iter().copied().cycle().take(n / 20 * 20).collect()
}

/// Times `gzip-decode` on 1 MiB of empty members against its declared work
/// (one unit is about 50 ns in release). Not a check: run it by hand, in
/// release, with `cargo test --release -p hexe-core --lib
/// gzip_member_timings -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, run by hand"]
fn gzip_member_timings() {
    let op = built("gzip-decode", json!({}));
    let input = empty_gzip_members(1 << 20);
    let work = op.cost(input.len()).work;
    let start = std::time::Instant::now();
    let out = op.apply(&input).expect("decodes");
    let ns = start.elapsed().as_nanos();
    assert!(out.is_empty());
    println!(
        "gzip-decode, {} empty members: {} ms, {work} units, {} ns/unit, {} ns/member",
        input.len() / 20,
        ns / 1_000_000,
        ns / u128::from(work.max(1)),
        ns / (input.len() as u128 / 20)
    );
}

#[test]
fn gzip_decode_charges_every_possible_member() {
    // TX-T2R regression: 1 MiB of empty members took 150 ms in a payload
    // run against a declared ~1 ms; each possible member is charged now.
    let op = built("gzip-decode", json!({}));
    let mib = empty_gzip_members(1 << 20);
    assert!(op.cost(mib.len()).work >= (mib.len() as u64 / 20) * 64);
    let run_in = |input: &[u8]| {
        let mut r = Recipe::new("t");
        r.operations
            .push(crate::recipe::RecipeOp::new("gzip-decode"));
        r.build(OpRegistry::builtin(), Profile::Payload)
            .expect("builds")
            .run(input, &RunLimits::default())
            .status
    };
    // 3.4 M units (~170 ms at ~50 ns a unit, measured 145 ms): within a
    // payload run's 2^22, and charged, so two such calls are not.
    assert!(op.cost(mib.len()).work > 3_300_000);
    assert_eq!(run_in(&mib), RunStatus::Ran);
    assert_eq!(run_in(&empty_gzip_members(64 << 10)), RunStatus::Ran);
}
