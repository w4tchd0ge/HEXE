---
id: crlf-response-splitting
title: Input Breaks Into Response Headers
status: proposed
kind: active
vulnerability_class: crlf-injection
taxonomy:
  cwe: [CWE-113]
  capec: []
  wstg: [WSTG-INPV-15]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, reflection]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point injects CR/LF sequences into the target's
response headers — HTTP response splitting. The signal is structural: a canary marker
placed after an injected line break appears as a new header line in the raw response
bytes, which HEXE judges on the raw message (rule 2).

## Preconditions

- An insertion point whose value is copied into a response header (header-value
  points, redirect targets, cookie values rank first).
- In scope; standard class; hard budget.

## Detection strategy

Send a templated shape carrying an encoded line-break canary at the point and inspect
the raw response head.

### Matched

The canary marker appears on a new header line in the raw response (a header the
baseline does not have), or the response head contains an unexpected extra header
block after the injected break — judged on raw bytes, span-exact.

### Not matched

The line-break sequence is rejected, encoded, or stripped: the response head matches
the baseline structure.

### Inconclusive

The value is not reflected into any header, the response is truncated mid-head, or a
proxy normalizes heads differently between hops.

## Probe contract

- Canary or templated probe shape: ONE minimal non-destructive canary ships in-box —
  `hexe\r\nX-Hexe-Canary: hexe` (a raw line break plus a harmless marker header name;
  user decision 2026-12-22, payload rule loosened globally). It only breaks header
  syntax: it runs nothing, reads no file, writes nothing, takes no data out and
  overloads nothing. The runner context-encodes it when splicing into value points,
  so the wire never carries a raw line break there; header points insert verbatim
  (`Encoding::None`) and are EXCLUDED from the check's contexts (fix 2026-12-23):
  there the break splits our own request head and a hit proves nothing about the
  response.
- Payload source: the in-box canary, plus a user-provided file (`payloads = "@crlf.txt"`
  in a project copy) for concrete line-break encodings per context.
- Required insertion-point capabilities: header-value and value points.
- Expected response transformations: none — judging is on raw bytes; display views
  never mutate them.

## Safety and limitations

- Standard class: the canary only adds a harmless marker header name.
- False positives: proxies that add their own headers — the baseline head structure
  is captured first, so only NEW lines count.
- False negatives: splitting that only manifests downstream of a normalizing proxy.

## Engine changes

None — raw-byte judging and `reflect`/`signature` on the head suffice.

## Validation

Local mock target: (1) matched — a handler that copies the value into a header
without stripping line breaks; (2) not matched — a handler that rejects or encodes
them; (3) inconclusive — truncated head; (4) budget cap — slow mock ends
`Inconclusive`.

## References

1. OWASP WSTG-INPV-15 Testing for HTTP Splitting Smuggling — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/15-Testing_for_HTTP_Splitting_Smuggling — accessed 2026-12-19
2. CWE-113: Improper Neutralization of CRLF Sequences in HTTP Headers — https://cwe.mitre.org/data/definitions/113.html — accessed 2026-12-19

## Built (2026-12-23)

- Implementation: `crates/hexe-core/src/scanner/checks/crlf-response-splitting.toml` (BUILTIN_CHECKS entry in `check.rs`, member of `injection-signals.profile.toml`), fixtures `crates/hexe-core/tests/scanner_gt/checks/sr3_crlf.rs` (16 runnable + 1 N/A). Red run at base `7060f0334` (fixtures only, lease `lease-1a2a37580c4-1a9447`): `test result: FAILED. 1 passed; 21 failed; 0 ignored; 0 measured; 1743 filtered out; finished in 0.85s` — all `unknown check`. Green run (filter `sr3`, whole family, lease `lease-1a2a387d3e0-9b9b23`): `test result: ok. 96 passed; 0 failed; 0 ignored; 0 measured; 1669 filtered out; finished in 20.00s` — the in-box canary alone fires on the vulnerable mock; the stripped twin, the quoted-marker negative, the WAF, random-500, cross-family and dynamic traps all stay quiet; truncation and budget cap end inconclusive.
- Detection: one `signature` member over the whole raw response (`body_only = false`, rule 2), `new_only` against the baseline, line-anchored pattern `(?m)^X-Hexe-Canary:` — the roadmap catalog pins technique `sig` for this check. `reflect` cannot express the judgment (it searches parsed header values, not the raw head), so no reflect member ships. Class: standard; severity high; budget `max_requests = 20`.
- Engine behavior discovered while building (no engine change made): header-value points insert payloads VERBATIM (`Encoding::None`), so at a header point the canary's line break splits the REQUEST head and the server just receives one more header — a hit proves nothing about the response. Per the coordinator (2026-12-23) `header.value` is out of the check's contexts and the header-point fixture is N/A. Value-copy splitting is exercised at the decoding value points (query, form, JSON, cookie); cookie points percent-encode control bytes, so they stay in contexts.
- False-hit fix (coordinator, 2026-12-23): the pattern is anchored at `\A` — `\A(?:[^\r\n]+\r?\n)+X-Hexe-Canary:` — so the match walks only complete head lines from the first raw byte (verified: the signature haystack is `response.as_bytes()` from offset 0; no engine change) and cannot cross the head/body blank line. The `trap_body_reflection` fixture (value reflected decoded in the BODY at a line start) pins this: added red-first against the old whole-response pattern, quiet under the head-anchored one. The `verify` text still asks a person to confirm head placement. The record's "truncated mid-head" inconclusive case is exercised as a response cut at the client's size limit (the harness's truncation mechanism), as with the LDAP/XPath siblings.
- Frontmatter `status`/`implementation` left for the merging coordinator: the one-commit-per-check rule (task checks-2) makes the implementing hash self-referential.
