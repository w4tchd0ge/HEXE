# Transmutations: Tier-1 operation lanes (T3–T7)

Five lanes build in parallel worktrees from the T2 tip (design: `transmutations-engine.md`
§2, §8, §10). A lane that needs anything outside what it owns **stops and reports**.

## Ownership
| Lane | Directory (under `crates/hexe-core/src/ops/`) | Operations |
|---|---|---|
| **T3** data format | `encoding/` | `base58-encode/-decode` (bs58), `base85-encode/-decode`, `charcode-`, `decimal-`, `binary-`, `octal-` `encode/-decode`, `quoted-printable-encode/-decode` (quoted_printable), `punycode-encode/-decode` (own, RFC 3492), `hexdump-encode` (adapter over `Transform::HexDump`), `hexdump-decode`, `ip-format`, `defang-ip`, `fang-ip`, `defang-url`, `fang-url`; new arguments on `hex-encode` (`delimiter`, `bytes_per_line`), `hex-decode` (`Auto`), `base64-decode` (`strict`), today's behaviour staying the default |
| **T4** utils | `text/` | `filter`, `sort`, `unique`, `reverse`, `head`, `tail`, `split`, `remove-whitespace`, `remove-null-bytes`, `pad-lines`, `count-occurrences`, `diff` (over `crate::compare::myers`) |
| **T5** hashing | `hashing/` | `sha224`, `sha384` (sha2), `sha3`, `keccak` (sha3), `ripemd`, `hmac` (`hmac::SimpleHmac` for SHA-3/Keccak), `crc32` (crc32fast), `bcrypt`, `scrypt`, `argon2` |
| **T6** extractors | `extract/` | `regex`, `strings`, `extract-ips`, `extract-emails`, `extract-urls`, `extract-domains`, `extract-hashes` |
| **T7** crypto | `crypto/` | `xor`, `xor-brute-force`, `rot13`, `rot47`, `aes-encrypt`, `aes-decrypt` (aes + cbc / ctr / aes-gcm), `jwt-decode` (adapter over `transmuter::jwt`), `jwt-verify`, `jwt-sign` (ring), `pbkdf2` |

Each lane also owns one new data file, `ops/testdata/cyberchef/<directory>.toml`, and
appends **one line at the end** of `docs/design/decisions.md` (keep both at merge).

**Never touched:** `ops/mod.rs`, `args.rs`, `registry.rs`, `adapter.rs`, `ops/flow/`,
another lane's directory, `recipe/**`, `transmuter/**` (adapters only call it),
`Cargo.toml`, `Cargo.lock`, `deny.toml`, `THIRD_PARTY_NOTICES.md` (it already covers
`testdata/cyberchef/`), `hexe-tui` sources. Two narrow exceptions: the Apprentice
refusal-card snapshots print how many operations exist (re-record with
`INSTA_UPDATE=always` for `every_prompt_state_at_every_size` and
`every_state_at_every_size` only); and T3 alone may edit the cases in `ops/tests.rs`
about its adapters and the operations whose arguments it extends. No test asserts the
total number of operations. If the Apprentice's `MAX_COOK_SCHEMA_BYTES` test fails,
stop and report.

**Crates.** Every vetted Tier-1 crate is already in `crates/hexe-core/Cargo.toml`
with its pin and features (`sha3`, `ripemd`, `crc32fast`, `hmac` 0.13, `pbkdf2`,
`bcrypt` =0.18.0 — raw `bcrypt::bcrypt(cost, salt, pw)` only, HEXE formats `$2b$` —
`scrypt` =0.11.0, `argon2`, `cbc`, `ctr`, `aes-gcm`, `bs58`, `quoted_printable`). A
lane adds no dependency and enables no feature; needing one is a stop-and-report.

**Registering.** `ops/<group>/mod.rs` already has the `mod` lines and `pub(super)
const CATALOG: &[OpSpec]`: add `<name>.rs`, `mod <name>;` and one `CATALOG` entry
(order = display order). `extract/` and `crypto/` need `#[cfg(test)] mod tests;` and
the file. Patterns: `encoding/url_encode.rs`, `hashing/hash.rs`, `text/find_replace.rs`.

## Per-operation checklist
1. **Id** kebab-case in `normalise_id` form: `<format>-encode` / `-decode`,
   `<cipher>-encrypt` / `-decrypt`, digests by name, else `<verb>-<noun>`.
2. **`OpSpec`**: `title`; `help` (one line, ≤ 60 characters); `description` (what it
   does, the standard, what happens to invalid UTF-8: passed through or
   `OpError::NotUtf8 { offset }`); `names` = other names it resolves by, at least
   CyberChef's (`"To Base58"`), unique in the registry; `keywords` = search words only.
3. **Arguments**: snake_case keys and choice values; every default builds; byte values
   are `ArgKind::Bytes` (keys: hex default, utf8, base64; delimiters: escaped default);
   keys and passphrases `secret: true`; no ambient randomness or clock (a salt, IV or
   `now` is an argument). A new argument on an existing operation defaults to today's
   behaviour.
4. **Build validates everything** (`ArgsError` keyed to the argument, never a secret's
   value in a message); a built operation fails only on its input.
5. **Cost**: override `Operation::cost` when work is not linear in the input or memory
   is held (table in the design note §2); absolute argument caps at build, as listed there.
6. **Caps**: output through `Capped` / `check_len` against `limit`; long loops call
   `cx.check()` at least every 64 KiB (`Operation::run`); regex only through the `regex`
   crate with `size_limit(1 << 20)` and patterns ≤ `MAX_PATTERN`.
7. **Never panics**: no `unwrap` / `expect` / indexing on input-derived values.

## Tests (`ops/<group>/tests.rs`)
- **Known answer from an external vector** per operation: the standard named for its
  category in the design note §10 (RFC / FIPS / NIST / published vectors), cited in a
  comment.
- **CyberChef parity** where no standard exists: pairs quoted as data in
  `ops/testdata/cyberchef/<directory>.toml`, in the format and with the header of
  `flow.toml` there (upstream path, commit hash, `Crown Copyright, Apache License
  2.0`; quoted: `name`, `input`, `expected`; `steps` are HEXE's translation; a
  deliberate difference carries HEXE's answer and `why`). Fetch upstream test files to
  a scratch directory outside the repository; never copy code or commit the copy. One
  test runs every case in the file.
- **Round trip** for codec pairs, and **no panic** on arbitrary bytes with arbitrary
  valid arguments and on arbitrary JSON arguments (proptest; the generic `ops::tests`
  proptests already run every `CATALOG` entry that builds from its defaults).
- **Refusals**: each cap and cost limit (over it fails, at it works); a wrong-length
  key is an `ArgsError` naming the key; an operation with a real cost is refused by
  `Profile::Payload` at build where the design says so (`RecipeError::TooCostly`).

Done when the gate is green (`.claude/skills/gate/gate.sh --keep-going -- --no-fail-fast`).
Commit `feat(ops): <group> operations [TX-T<n>]`; report ids built, skipped (why), differences.

# Tier 2 lanes (T11–T16)

Six lanes from the `feat/tx-tier2-prep` tip (TX-T2P: the Tier-2 crates are in the
manifest). Same ownership rules, per-operation checklist and tests as Tier 1 above;
the backlog is `transmutations-engine.md` §8 (Tier-2 rows). Branch `feat/tx-t<n>-<name>`.

| Lane | Directory | Operations (ids from §8) |
|---|---|---|
| **T11** compression | `compression/` | `gzip-encode`, `zlib-encode`, `zlib-decode`, `deflate-encode`, `bzip2-decode`, `lzma-encode`, `lzma-decode`, `lz4-encode`, `lz4-decode`; `gzip-decode` / `deflate-decode` exist |
| **T12** classic ciphers | `crypto/` (new files only) | `des-`, `triple-des-`, `blowfish-` `encrypt`/`decrypt`, `rc4`, `vigenere-`, `affine-`, `rail-fence-`, `a1z26-`, `bacon-` `encode`/`decode`, `atbash` |
| **T13** date and time | `datetime/` | `unix-to-datetime`, `datetime-to-unix`, `translate-datetime`, `filetime-to-unix`, `unix-to-filetime` |
| **T14** public key | `pubkey/` | `x509-parse`, `asn1-parse`, `pem-to-hex`, `hex-to-pem` |
| **T15** arithmetic/logic | `logic/` | `add`, `sub`, `and`, `or`, `not`, `shift-left`, `shift-right`, `rotate-left`, `rotate-right` |
| **T16** formats | `formats/` | `xml-beautify`, `xml-minify`, `sql-beautify`, `sql-minify`, `html-beautify`; `json-beautify` / `-minify` exist |

**Never touched** (as Tier 1): `ops/mod.rs` (it names every Tier-2 crate already),
`args.rs`, `registry.rs`, `adapter.rs`, `ops/flow/`, another lane's directory,
`recipe/**`, `transmuter/**`, both `Cargo.toml`s, `Cargo.lock`, `deny.toml`,
`THIRD_PARTY_NOTICES.md`, `hexe-tui`. T12 shares `crypto/` with the Tier-1 files: it
adds modules, `mod` lines, `CATALOG` entries and cases at the end of `crypto/tests.rs`,
and may reuse (not change) `crypto/mod.rs` helpers (`typed`, `invalid`, `push_hex`).
An operation outside its row (CyberChef's `Parse DateTime`, `DateTime Delta`,
`Get Time`, `Parse X.509 CRL`, OID ↔ hex, CSS/JS beautify, `LZString`, Zip, `XOR`
in logic) is not built: report it. Each lane appends one `decisions.md` line at the end
and owns `ops/testdata/cyberchef/<directory>.toml` (T12 appends to `crypto.toml`).

**Shared tests (Tier-1 lessons).** Assume no operation list or count anywhere (no
real id as "unknown", no count in a test); `7` is a valid `Int` for any argument and
any operation may refuse a value with a typed error; required arguments are filled
with a test value by the generic proptests, so every key/IV is `ArgSpec::required`.
The Apprentice card snapshots may be re-recorded (the two named above). The
`MAX_COOK_SCHEMA_BYTES` (24 KiB) test held 18.8 KiB with 96 operations, ~200 bytes
each: one lane fits, all six do not, so a lane whose run fails it stops and reports,
and the Tier-2 integration raises the bound.

**Crate rules** (dep-vet 2026-11-30; `decisions.md` TX-T2P). A lane adds no crate
and enables no feature (`time` has `parsing`/`formatting` only: no `macros`, no
`local-offset`).
- **T11.** `flate2` (`rust_backend`) for gzip/zlib/deflate both ways: gzip header
  mtime 0, no name/comment unless given as arguments. Decoders go through the
  Transmuter's capped readers (`transmuter::compress`, read-only to the lane: call its
  `*_within` with `limit`) or a `Read::take(limit + 1)` of their own. `deflate-decode`
  keeps today's zlib-then-raw default; `zlib-decode` is zlib only, and the name
  `Zlib Inflate` moves to it (`Raw Inflate` stays; *as built after TX-T2R:* `Zlib Inflate` stays on `deflate-decode`, `zlib-decode` is `Zlib Inflate (strict)`). CyberChef's inflate options:
  `start_index` (Int) and `verify` (Toggle, Adler/CRC check) only; its buffer-size
  options have no meaning here. Deflate/zlib/gzip encode: `level` (`dynamic`,
  `fixed` is not available in flate2: report the difference, `none` = stored).
  `bzip2-rs` decode only, **always inside `crate::contain::contained`** (it can
  `unreachable!`/`expect` on hostile input), read through `DecoderReader` under the
  cap; `bzip2-encode` skipped. `lzma-rust2`: `.lzma` (CyberChef "LZMA") and XZ through
  `LzmaReader` / `XzReader` **`new_mem_limit` constructors only** (a memory limit
  from `Cost::memory`, e.g. 64 MiB); never the `optimization` feature. `lz4_flex`:
  frame format; untrusted input only through `frame::FrameDecoder` (never
  `block::decompress_size_prepended`). Every decoder: the output cap, `cx.check()`
  every 64 KiB, a declared memory cost, and a bomb test (1 KiB in, cap + 1 out fails).
- **T12.** `des` `=0.8.1` (`Des`, `TdesEde3`: CyberChef's 24-byte key), `blowfish`
  `=0.9.1` (big-endian `Blowfish`, key 4–56 bytes), `rc4` `=0.1.0`, all on `cipher`
  0.4 with `cbc` 0.1.2 and `ctr` 0.9.2; ECB through the block cipher's padded API as
  `aes.rs` does. CFB/OFB skipped (no crate, as AES). Modes: CBC, CTR, ECB (+ the
  no-padding variants CyberChef lists). Keys and IVs `required` + `secret`, IV 8 bytes,
  never drawn. `rc4`'s key size is a type parameter: dispatch the runtime length
  (1–256 bytes) to `Rc4<cipher::consts::U<n>>` by a macro, never hand-rolled RC4;
  CyberChef's `RC4 Drop` is a `drop` argument (bytes, default 0) with `RC4 Drop` as a
  keyword, not a second operation. Classical ciphers are own code: non-letters pass
  through, case kept (CyberChef); Affine `a` must be coprime with 26 (build error
  naming `a`); Rail Fence `rails` ≥ 2 and `offset`; Bacon both alphabets (24/26 letters)
  and translations; A1Z26 with a `delimiter` (`Bytes`, escaped). Vigenère key is a
  `secret` text argument (letters only, build error otherwise).
- **T13.** `time` 0.3 only, **no `chrono`**: UTC and fixed `±hh:mm` offsets, no named
  zones, no strftime/moment strings. Units `s`/`ms`/`us`/`ns`; output and input
  formats are a fixed choice list (RFC 3339, RFC 2822, ISO 8601, CyberChef's default
  `ddd D MMMM YYYY HH:mm:ss` written as a `time` format description at build, a few
  more); a value outside `time`'s range is the input's `OpError`. FILETIME: 100 ns
  ticks since 1601, input decimal / hex BE / hex LE, output units; nothing reads the
  clock (no `Get Time`).
- **T14.** `x509-parser` 0.18 (with `time`), `der-parser` 10.0.0 (`parse_der_recursive` with a
  depth cap ≤ 64; never unbounded recursion), `pem` 4. Input capped (1 MiB) before any
  parse, `pem::parse_many` included; `x509-parse` input `pem`/`der`/`hex`/`base64`;
  the text report layout is HEXE's own (no CyberChef parity for it, test the fields);
  `asn1-parse` takes CyberChef's `start_index` and `truncate_length` (32); `hex-to-pem`
  `header` (default `CERTIFICATE`).
- **T15.** Own code, no crate. Key is `ArgKind::Bytes` (hex default, as CyberChef's
  toggle string), not secret; an empty key returns the input. `shift-right` has
  `logical`/`arithmetic`; `rotate-*` `amount` and CyberChef's `carry` toggle; `not`
  takes no argument. `xor` already exists in `crypto/` with the schemes (no logic
  `xor`); ADD/SUB/AND/OR have no scheme in CyberChef and get none here.
- **T16.** XML with `quick-xml` 0.37 (event reader, no DTD or entity expansion, a
  nesting cap); `xml-beautify` `indent` (escaped `Bytes`, CyberChef `\t`),
  `xml-minify` `preserve_comments`. SQL with `sqlformat` 0.5.0: it has no
  cancellation and returns a `String`, so the input is capped (≤ 256 KiB) and the
  cost declared quadratic so it never runs on the inline budget; `sql-minify` is
  `FormatOptions { inline: true, .. }` plus comment removal (CyberChef vkbeautify
  drops comments; pin with its pairs). `html-beautify` is own code: whitespace between
  tags only, never inside `pre`/`textarea`/`script`/`style` (stop and report if that
  is not safe); no CyberChef counterpart. **`html-minify` skipped** (no safe
  whitespace rule without a full HTML model, said in §8).
