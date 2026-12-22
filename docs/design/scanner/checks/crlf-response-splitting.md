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

- Canary or templated probe shape: a line-break canary template (encoded CR/LF shape
  plus a marker name); concrete encodings per context are user-supplied, not shipped.
- Payload source: user-provided file (`payloads = "@file"`).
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
