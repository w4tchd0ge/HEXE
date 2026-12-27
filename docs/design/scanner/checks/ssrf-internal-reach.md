---
id: ssrf-internal-reach
title: Internal Address Fetched Through Input (In-Band)
status: proposed
kind: active
vulnerability_class: server-side-request-forgery
taxonomy:
  cwe: [CWE-918]
  capec: []
  wstg: [WSTG-INPV-19]
  owasp: []
contexts: [insertion-point]
detection: [response-diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

> **Coded 2026-12-26 (build-free session, user instruction; worktree `/mnt/junk/scanner-next`)**:
> implemented build-free — NOT COMPILED, UNTESTED; red-first procedure in the commit
> message. Elli's SSRF decision 2026-12-26 is realized as fixed in-box pairs: a =
> `http://192.0.2.1/hexe{{nonce}}` (reserved TEST-NET-1), b = `http://127.0.0.1:9/…`
> and `http://127.0.0.1:7/…` only (no other spelling or port; no RFC1918, link-local
> or cloud-metadata addresses); class standard as this record already states. The
> record's engine claim ("None — pair + diff suffice") is CONFIRMED viable
> (boolean-differential is the green precedent; pair strings interpolate {{nonce}}
> and {{params.*}} at run time, runner.rs:887). Deviations vs this record: (1) real
> target lists go in a project copy editing the [[check.pair]] strings — the pair
> mechanism excludes a payloads list (check.rs:954-958) and a built-in cannot use
> `@file` (NoFileResolver), so the original `payloads = "@file"` wording is not
> realizable for a pair check; (2) "no fetch behaviour" reads not-matched, not
> inconclusive (the pair judge reads b ≈ a as no differential; `twin_no_fetch` pins
> it); (3) the validator-with-distinct-error false-positive class WOULD fire (a
> different error text is all a closed port gives) — documented in Safety and
> REPORT.md with the manual confirmation in `verify`, judgement not loosened, per
> Elli; not pinned as a quiet twin because the engine has no fetch-proof signal;
> (4) detection mirrors the green boolean-differential configuration (diff
> [status, length, body_similarity] capped 0.8 + negated 5xx signature, mode "all",
> default canary controls whose answers set the diff floor — repeat controls would
> make a pure echo app fire); fetch failures answered with 5xx stay quiet (FN class,
> noted in Safety); (5) severity high (the record names none; CWE-918 lead grade,
> same as boolean-differential); (6) contexts are the three value points
> param/form/json (header and cookie URL points are out of contexts — N/A fixtures
> pin it); (7) no [check.hints] table (QA-2821). The Probe contract, Safety and
> Validation sections above are updated per Elli's decision. status/implementation
> left for the coordinator until green.

## Summary

Detect server-side request forgery judged in-band: a URL-shaped input makes the
target fetch an address, and the response reveals what came back. Complements the
existing out-of-band `external-interaction` check (which watches the Oracle) with a
response-diff signal that needs no OAST backend.

## Preconditions

- An insertion point whose current value is URL-shaped (value hints rank it first).
- In scope; standard class; hard budget. The probed addresses are canary addresses
  from the reserved example space or user-supplied, never real internal hosts.

## Detection strategy

Send paired URL shapes at the point: one naming a canary external address, one naming
a canary internal-style address (loopback/RFC1918-shaped templates), and judge the
responses against controls.

### Matched

The internal-style shape produces a materially different response from the external
shape and from the controls (status, length or body similarity beyond the noise
margin) — the server treated the two destinations differently, per the public SSRF
description.

### Not matched

Both shapes answer like the controls (uniform refusal or uniform fetch behaviour).

### Inconclusive

The value is not fetched at all, responses are truncated, or a WAF answers every
URL-shaped input identically.

## Probe contract

- Canary or templated probe shape: URL templates naming canary hosts (external vs
  internal-style); no real internal addresses are probed.
- In-box shapes are FIXED (Elli's decision 2026-12-26): pair a (external side) stays
  the reserved TEST-NET-1 address `http://192.0.2.1/hexe{{nonce}}` (RFC 5737, never
  assigned); pair b (internal side) is ONLY `http://127.0.0.1:9/hexe{{nonce}}` and
  `http://127.0.0.1:7/hexe{{nonce}}` — loopback on the normally closed discard/echo
  ports, no other spelling, no other port. NOT in the box: RFC1918, link-local,
  cloud-metadata addresses (HEXE cannot know what is behind them).
- Payload source: everything else only from the user's own file — realized as a
  project copy editing the `[[check.pair]]` strings, because the pair mechanism
  excludes a payloads list and a built-in cannot use `@file` (deviation from the
  original `payloads = "@file"` wording, recorded in the Built note).
- Required insertion-point capabilities: URL-shaped value points.
- Expected response transformations: body similarity, status, length.

## Safety and limitations

- Standard class (Elli: not intrusive): canary addresses only; the check never probes
  real internal services unless the user supplies them in a project copy.
- The signal is a LEAD, not proof of a fetch: a different answer for the
  internal-style address can be a validator refusing internal names with its own
  distinct error text, and a closed port cannot be told apart from a refusal by
  answer text alone. The `verify` note says to confirm a fetch actually happened
  (target logs, or a canary HTTP service on a port the operator controls). The
  closed-port-vs-refusal ambiguity is recorded in REPORT.md; the judgement is not
  loosened (Elli).
- False positives: URL validators that reject internal-style names with a distinct
  error — that is a validation difference, not a fetch; such a validator WOULD fire
  (known false-positive class, documented rather than pinned as a quiet twin —
  see REPORT.md). False negatives: blind SSRF with uniform responses — covered by
  the OOB family; fetch failures answered with 5xx stay quiet (the negated 5xx
  member; the error-dialect family covers error texts).

## Engine changes

None — `pair` + `diff` (SC5) suffice.

## Validation

Local mock target (the mocks judge the URL string only; they never dial out):
(1) matched — a fetch handler answering the loopback canary with a distinct page
while the TEST-NET canary answers exactly like the original value (pair semantics:
a behaves like the baseline, b differs from a and matches the full detect);
(2) not matched — a handler that refuses all URLs uniformly (a ≈ b, no
differential); (3) no fetch behaviour reads NOT-MATCHED, not the inconclusive this
section originally wanted — the pair judge reads b ≈ a as no differential
(deviation, pinned by `twin_no_fetch`); (4) budget cap — a pair is sent whole or
not at all, so the second pair refused ends `Inconclusive` ("budget exhausted · k
of N pairs sent"). Plus: the echo trap (answers differing only by their own echo
stay quiet — the default canary controls set the diff floor) and the truncation
case (the internal answer cut at the client's size limit).

## References

1. OWASP WSTG-INPV-19 Testing for Server-Side Request Forgery — https://wstg.owasp.org/v4.2/4-Web_Application_Security_Testing/07-Input_Validation_Testing/19-Testing_for_Server-Side_Request_Forgery/ — accessed 2026-12-19
2. CWE-918: Server-Side Request Forgery — https://cwe.mitre.org/data/definitions/918.html — accessed 2026-12-19
