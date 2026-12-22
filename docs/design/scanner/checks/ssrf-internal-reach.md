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
- Payload source: user-provided file (`payloads = "@file"`) for real target lists.
- Required insertion-point capabilities: URL-shaped value points.
- Expected response transformations: body similarity, status, length.

## Safety and limitations

- Standard class: canary addresses only; the check never probes real internal
  services unless the user supplies them.
- False positives: URL validators that reject internal-style names with a distinct
  error — that is a validation difference, not a fetch; the `verify` note says to
  confirm a fetch actually happened.
- False negatives: blind SSRF with uniform responses — covered by the OOB family.

## Engine changes

None — `pair` + `diff` (SC5) suffice.

## Validation

Local mock target: (1) matched — a handler that fetches the given URL and returns
different content for the two canary addresses; (2) not matched — a handler that
refuses all URLs uniformly; (3) inconclusive — no fetch behaviour; (4) budget cap —
slow mock ends `Inconclusive`.

## References

1. OWASP WSTG-INPV-19 Testing for Server-Side Request Forgery — https://wstg.owasp.org/v4.2/4-Web_Application_Security_Testing/07-Input_Validation_Testing/19-Testing_for_Server-Side_Request_Forgery/ — accessed 2026-12-19
2. CWE-918: Server-Side Request Forgery — https://cwe.mitre.org/data/definitions/918.html — accessed 2026-12-19
